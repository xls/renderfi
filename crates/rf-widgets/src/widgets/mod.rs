//! Form and editor widgets: select, menus, checkbox, toggle, slider,
//! number field, color picker, tooltips and plain buttons; dialogs,
//! toasts, combo-box, date-picker and time-picker; and a second pack (see
//! `pack.rs`): toolbar, tabs, accordion, radio groups and segmented
//! controls, progress and spinner, breadcrumbs, search and password fields.
//!
//! # Use
//!
//! ```no_run
//! use renderfi::{Input, Ui};
//! use rf_widgets::{Widgets, WidgetsInfo};
//! let mut ui = Ui::new();
//! let mut widgets = Widgets::install(&mut ui, &WidgetsInfo::default()).unwrap(); // the types, the default look
//! let root = ui.load_markup(r#"<box>
//!     <slider id="volume" max="100" step="5" value="50" on-change="volume"/>
//!     <select value="b" on-change="pick"><option value="a">A</option><option value="b">B</option></select>
//!   </box>"#).unwrap();
//! ui.set_root(root).unwrap();
//! ui.update(800.0, 600.0);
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
//! Every widget is a node type that `register` adds. Its state lives in
//! its properties (`value`, `checked`, `min`, ...), so markup, data
//! bindings (`value={obj.x}`) and code all set it the same way. The parts a
//! widget shows (a thumb, arrows, a label) are child nodes it adds itself;
//! [`Widgets::frame`] keeps them in sync with the properties.
//!
//! A widget reports a change as an [`Action`] with the name of its
//! `on-change` property and the event "change". Read the new state with
//! the module functions ([`select::value`], [`slider::value`], ...).
//!
//! Handlers, cursors and roles are defaults of the widget types, so they
//! are not set on every node (see `register`). Widgets take part in the
//! core's focus: a click or Tab focuses them, and their `on-key` sends the
//! keys to [`Widgets::handle`]. Their `on-hover` starts tooltips and
//! switches open menus.
//!
//! Popups (select lists, menus, the color picker) are nodes in the top
//! layer near their widget in the tree: drawn on top, styled in place. An open popup has
//! the keyboard focus and gives it back when it closes. Popups close with
//! `on-dismiss`: a press outside or Escape.
//!
//! # Looks
//!
//! The widgets set only the styles they need to work. [`STYLE`] is a
//! default look that uses theme variables with fallbacks (`--rf-accent`,
//! `--rf-field`, `--rf-line`, `--rf-fg`, `--rf-muted`, `--rf-button`, `--rf-button-hover`,
//! `--rf-header`, `--rf-accent-fg`). Style the types and classes with CSS:
//! `select`, `popup`, `popup-item`, `popup-text`, `checkbox`, `check-label`,
//! `slider-thumb`, ...
//! Every part also answers to `widget::part(name)`: `slider::part(thumb)`.
//! A whole other look is a skin: see [`crate::skin`].

#[cfg(feature = "autofill")]
pub mod autofill;
#[cfg(feature = "code-editor")]
mod code_find;
#[cfg(feature = "pickers")]
mod color_popup;
mod composite;
mod edit_menu;
mod field;
mod lang;
mod list;
mod overlay;
mod rich_doc;
mod pack;
mod parts;
mod shared;
mod tooltip;

pub mod accordion;
pub mod breadcrumbs;
pub mod check;
#[cfg(feature = "pickers")]
pub mod color;
pub mod combo;
#[cfg(feature = "pickers")]
pub mod date;
#[cfg(feature = "pickers")]
pub mod date_picker;
pub mod dialog;
pub mod drawer;
pub mod menu;
#[cfg(feature = "pickers")]
pub mod time_picker;
pub mod toast;
pub use lang::{LANGUAGES, LAYER as LANGUAGE_LAYER, english as english_text, language_text};
pub mod number;
#[cfg(feature = "property-grid")]
pub mod property_grid;
#[cfg(not(feature = "property-grid"))]
#[path = "off/property_grid.rs"]
mod property_grid;
#[cfg(not(feature = "pickers"))]
#[path = "off/pickers.rs"]
mod pickers_off;
#[cfg(not(feature = "pickers"))]
use pickers_off::{color, color_popup, date_picker, time_picker};
pub mod password;
pub mod progress;
pub mod radio;
pub mod search;
pub mod select;
pub mod ruler;
pub mod shortcut;
pub mod slider;
pub mod tabs;
pub mod toolbar;
#[cfg(feature = "tree-view")]
pub mod tree_view;
#[cfg(not(feature = "tree-view"))]
#[path = "off/tree_view.rs"]
mod tree_view;

#[cfg(feature = "code-editor")]
pub use code_find::{FindBarNodes, FindMode};
pub use composite::{Composite, CompositeCx};
pub use list::ListSpec;

use crate::tree::{add_type, ancestors, inside, is, prop, root_rect, type_id};
use renderfi::{Action, Atom, Error, Input, Key, Kind, NodeId, Rect, TypeId, Ui, UiHook, Value, atoms};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Action names the widgets put on their nodes. All start with [`ACTION_PREFIX`].
pub(crate) mod action {
    pub const SELECT: &str = "widget:select";
    pub const MENU: &str = "widget:menu";
    pub const ITEM: &str = "widget:item";
    pub const DISMISS: &str = "widget:dismiss";
    pub const CHECK: &str = "widget:check";
    pub const SLIDER: &str = "widget:slider";
    pub const RULER: &str = "widget:ruler";
    pub const NUMBER: &str = "widget:number";
    pub const NUMBER_STEP: &str = "widget:number-step";
    pub const NUMBER_SUBMIT: &str = "widget:number-submit";
    pub const COLOR: &str = "widget:color";
    pub const COLOR_SV: &str = "widget:color-sv";
    pub const COLOR_HUE: &str = "widget:color-hue";
    pub const COLOR_HEX: &str = "widget:color-hex";
    /// Press, click, double-click and drag on tree-view rows.
    pub const TREE: &str = "widget:tree";
    pub const TREE_RENAME: &str = "widget:tree-rename";
    /// A click on a tree-column (sorting) and a drag of its right edge.
    pub const TREE_COLUMN: &str = "widget:tree-column";
    pub const TREE_GRIP: &str = "widget:tree-column-grip";
    /// `on-key` of the widgets and popups: keys from the focused node.
    pub const KEY: &str = "widget:key";
    /// `on-hover` of the widgets with a tooltip.
    pub const TIP: &str = "widget:tip";
    pub const DIALOG_BUTTON: &str = "widget:dialog-button";
    pub const DIALOG_CLOSE: &str = "widget:dialog-close";
    pub const DIALOG_SUBMIT: &str = "widget:dialog-submit";
    pub const DIALOG_DRAG: &str = "widget:dialog-drag";
    /// A drag on a drawer (a swipe to close it).
    pub const DRAWER_DRAG: &str = "widget:drawer-drag";
    pub const TOAST: &str = "widget:toast";
    pub const TOAST_ACTION: &str = "widget:toast-action";
    pub const TOAST_CLOSE: &str = "widget:toast-close";
    /// The buttons of an open pile of toasts: Clear all, Show less.
    pub const TOAST_CLEAR: &str = "widget:toast-clear";
    pub const TOAST_LESS: &str = "widget:toast-less";
    pub const COMBO_INPUT: &str = "widget:combo-input";
    pub const COMBO_ARROW: &str = "widget:combo-arrow";
    pub const DATE_BUTTON: &str = "widget:date-button";
    /// Typing and Enter in the field of a date-picker.
    pub const DATE_INPUT: &str = "widget:date-input";
    /// Clicks in the calendar of a date-picker.
    pub const CALENDAR: &str = "widget:calendar";
    // property-grid: its headers and group rows (click), and the `on-change` of its editors.
    // Every name of the grid starts with this one.
    pub const PROP: &str = "widget:prop";
    pub const PROP_SEARCH: &str = "widget:prop-search";
    pub const PROP_BROWSE: &str = "widget:prop-browse";
    pub const PROP_COPY: &str = "widget:prop-copy";
    pub const PROP_PASTE: &str = "widget:prop-paste";
    pub const PROP_RESET: &str = "widget:prop-reset";
    /// Copy and Select All in a property grid's menu: on the text clicked.
    pub const PROP_TEXT_COPY: &str = "widget:prop-text-copy";
    pub const PROP_TEXT_SELECT_ALL: &str = "widget:prop-text-select-all";
}

/// Every action with this prefix belongs to [`Widgets::handle`].
pub const ACTION_PREFIX: &str = "widget:";

/// What a [`Widgets`] shares with its watch in the UI.
#[derive(Default)]
struct Link {
    /// [`Widgets::input`] is at work: the events are its own.
    inside: AtomicBool,
    /// `missed` has actions.
    waiting: AtomicBool,
    /// The widgets' own actions that a direct `Ui::input` made.
    missed: Mutex<Vec<Action>>,
}

impl Link {
    fn keep(&self, actions: &[Action]) {
        let mut missed = self.missed.lock().unwrap_or_else(|e| e.into_inner());
        missed.extend(actions.iter().filter(|a| a.name.starts_with(ACTION_PREFIX)).cloned());
        self.waiting.store(!missed.is_empty(), Ordering::Relaxed);
    }

    fn forget(&self, a: &Action) {
        let mut missed = self.missed.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = missed.iter().position(|m| m == a) {
            missed.remove(i);
        }
        self.waiting.store(!missed.is_empty(), Ordering::Relaxed);
    }

    fn take(&self) -> Vec<Action> {
        self.waiting.store(false, Ordering::Relaxed);
        std::mem::take(&mut *self.missed.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

/// The watch of an app's [`Widgets`] in the UI (a [`UiHook`]). The app
/// should give its input to [`Widgets::input`]. When it calls
/// `Ui::input` itself, the watch keeps the widgets' own actions, and
/// the widgets take them at the next [`Widgets::handle`] or
/// [`Widgets::frame`]. So a call to `Ui::input` cannot leave the widgets
/// without their actions. While `Widgets::input` runs, the watch costs
/// one atomic read per event.
struct Watch(Arc<Link>);

impl UiHook for Watch {
    fn input(&mut self, ui: &mut Ui, input: &Input) -> Option<Vec<Action>> {
        // (`Widgets::input` is at work, or the `Widgets` is gone)
        if self.0.inside.load(Ordering::Relaxed) || Arc::strong_count(&self.0) == 1 {
            return None;
        }
        let actions = ui.input(input.clone());
        self.0.keep(&actions);
        Some(actions)
    }
}

/// [`Widgets`] that live in the UI ([`Widgets::attach`]).
struct Attached(Widgets);

impl UiHook for Attached {
    fn input(&mut self, ui: &mut Ui, input: &Input) -> Option<Vec<Action>> {
        Some(self.0.input(ui, input.clone()))
    }

    fn updated(&mut self, ui: &mut Ui) {
        if self.0.frame(ui) {
            ui.request_redraw();
        }
        for action in self.0.take_actions() {
            ui.push_action(action);
        }
    }
}

/// A `required` widget whose `validity` was set by hand (in markup or by
/// the app) follows its value from then on: it is `valid` as soon as it
/// is filled or checked (`user-valid`: the user mended it), and
/// `user-invalid` when it is empty again. So an
/// error shown on it goes away with the change that mends it, not at the
/// next submit. Inside a `form` rf-app-kit keeps the validity (with all
/// its rules); a widget without `validity` is left alone.
fn follow_required(ui: &mut Ui, node: NodeId) -> Result<(), Error> {
    let ctx = ui.context();
    let Some(Value::Atom(validity)) = ctx.get_set(node, atoms::VALIDITY).cloned() else { return Ok(()) };
    let required = ctx.intern("required");
    if validity == atoms::NONE || ctx.get_set(node, required) != Some(&Value::Bool(true)) {
        return Ok(());
    }
    if crate::tree::ancestors(ui, node).any(|n| crate::tree::is_a(ui, n, "form")) {
        return Ok(());
    }
    // the value as rf-app-kit reads it: `value`, else `checked`
    let value = ctx.intern("value");
    let has_value = ctx.type_info(node).is_some_and(|t| t.property(value).is_some());
    let empty = match ui.get(node, if has_value { value } else { atoms::CHECKED }) {
        Ok(Value::String(s)) => s.is_empty(),
        Ok(Value::Bool(b)) => !b,
        Ok(Value::Null) | Err(_) => true,
        Ok(_) => false,
    };
    let want = match (empty, validity) {
        (false, atoms::INVALID | atoms::USER_INVALID) => atoms::USER_VALID,
        (true, atoms::VALID | atoms::USER_VALID) => atoms::USER_INVALID,
        _ => return Ok(()),
    };
    ui.set(node, atoms::VALIDITY, Value::Atom(want))
}

impl Widgets {
    /// Move the widgets into the UI (as a [`UiHook`]). From then on the
    /// app calls only `Ui::input` and `Ui::update`:
    ///
    /// - `Ui::input` is [`Widgets::input`]: it runs the widgets and
    ///   returns the actions for the app.
    /// - `Ui::update` ends with [`Widgets::frame`]. When the widgets need
    ///   one more frame, the UI asks for a redraw. Actions that time made
    ///   (a search field's late change) come from `Ui::take_actions`.
    ///
    /// Reach the widgets with [`Widgets::with`], and take them back with
    /// [`Widgets::detach`]. Hooks that the host put in front (rf-app's
    /// developer tools) still see the input first.
    pub fn attach(self, ui: &mut Ui) {
        ui.add_hook(Box::new(Attached(self)));
    }

    /// Run `f` with the widgets that live in the UI ([`Widgets::attach`])
    /// and the UI. `None` when the UI has no widgets in it.
    pub fn with<R>(ui: &mut Ui, f: impl FnOnce(&mut Widgets, &mut Ui) -> R) -> Option<R> {
        ui.with_hook(|attached: &mut Attached, ui| f(&mut attached.0, ui))
    }

    /// True when a `Widgets` runs for `ui`: one that lives in it
    /// ([`Widgets::attach`]) or one that the app keeps ([`Widgets::new`]).
    /// Without one, the parts that the widgets make at run time are
    /// missing: popups of selects and menus, tooltips, the code editor's
    /// completion list, signature help, hover and find bar.
    pub fn running(ui: &Ui) -> bool {
        ui.has_hook::<Watch>()
    }

    /// Take the widgets out of the UI again ([`Widgets::attach`]).
    pub fn detach(ui: &mut Ui) -> Option<Widgets> {
        let hook: Box<dyn std::any::Any> = ui.take_hook::<Attached>()?;
        hook.downcast::<Attached>().ok().map(|attached| attached.0)
    }
}

/// The default look. [`crate::install`] loads it as the stylesheet
/// `widgets`, before the app's own stylesheets. It is
/// `src/widgets/widgets.css` without its comments (build.rs): each rule is
/// at the line and the column it has in the file.
pub const STYLE: &str = include_str!(concat!(env!("OUT_DIR"), "/widgets.css"));

/// Seconds the pointer must rest on a node before its tooltip shows.
pub const TOOLTIP_DELAY: f64 = 0.5;

/// Icons the widgets use, registered as `<svg src="rf-...">`.
const ICONS: &[(&str, &str)] = &[
    ("rf-check", r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M3.5 8.5 L6.5 11.5 L12.5 4.5"/></svg>"#),
    ("rf-up", r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M4 10 L8 6 L12 10"/></svg>"#),
    ("rf-down", r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M4 6 L8 10 L12 6"/></svg>"#),
    ("rf-left", r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M10 4 L6 8 L10 12"/></svg>"#),
    ("rf-right", r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M6 4 L10 8 L6 12"/></svg>"#),
    ("rf-eye", r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M1.5 8 C3.5 4.5 5.5 3.5 8 3.5 C10.5 3.5 12.5 4.5 14.5 8 C12.5 11.5 10.5 12.5 8 12.5 C5.5 12.5 3.5 11.5 1.5 8 Z"/><circle cx="8" cy="8" r="2.2"/></svg>"#),
    ("rf-eye-off", r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M2 9.5 C4 11.5 6 12 8 12 C10 12 12 11.5 14 9.5"/><path d="M4 11 L3 12.5 M8 12 L8 13.8 M12 11 L13 12.5"/></svg>"#),
    ("rf-lock", r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><rect x="3.5" y="7" width="9" height="6.5" rx="1.2"/><path d="M5.5 7 L5.5 5 C5.5 3.3 6.6 2.3 8 2.3 C9.4 2.3 10.5 3.3 10.5 5 L10.5 7"/></svg>"#),
    ("rf-eye-slash", r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M1.5 8 C3.5 4.5 5.5 3.5 8 3.5 C10.5 3.5 12.5 4.5 14.5 8 C12.5 11.5 10.5 12.5 8 12.5 C5.5 12.5 3.5 11.5 1.5 8 Z"/><circle cx="8" cy="8" r="2.2"/><path d="M2.5 13.5 L13.5 2.5"/></svg>"#),
    ("rf-more", r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M3.5 4 L7.5 8 L3.5 12 M8.5 4 L12.5 8 L8.5 12"/></svg>"#),
    ("rf-close", r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M4.5 4.5 L11.5 11.5 M11.5 4.5 L4.5 11.5"/></svg>"#),
    ("rf-search", r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"><circle cx="7" cy="7" r="4.5"/><path d="M10.4 10.4 L14 14"/></svg>"#),
    ("rf-spinner", r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="8" cy="8" r="6" opacity="0.25"/><path d="M8 2 A6 6 0 0 1 14 8"/></svg>"#),
    ("rf-unlock", r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><rect x="3.5" y="7" width="9" height="6.5" rx="1.2"/><path d="M5.5 7 L5.5 5 C5.5 3.3 6.6 2.3 8 2.3 C9.2 2.3 10.1 3 10.4 4.2"/></svg>"#),
    ("rf-close", r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"><path d="M4.5 4.5 L11.5 11.5 M11.5 4.5 L4.5 11.5"/></svg>"#),
    ("rf-calendar", r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><rect x="2.5" y="3.5" width="11" height="10" rx="1.5"/><path d="M2.5 6.5 L13.5 6.5 M5.5 2 L5.5 4.5 M10.5 2 L10.5 4.5"/></svg>"#),
    ("rf-file", r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round"><path d="M4 1.8 L9.6 1.8 L12.5 4.7 L12.5 14.2 L4 14.2 Z"/><path d="M9.5 1.8 L9.5 4.8 L12.5 4.8"/></svg>"#),
    ("rf-folder", r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round"><path d="M1.8 4 L6 4 L7.4 5.5 L14.2 5.5 L14.2 13 L1.8 13 Z"/></svg>"#),
    ("rf-image", r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round"><rect x="2" y="3" width="12" height="10" rx="1.2"/><circle cx="5.6" cy="6.4" r="1.1"/><path d="M2.5 12 L6.5 8.5 L9 10.5 L11 9 L13.5 11.5"/></svg>"#),
    ("rf-info", r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><circle cx="8" cy="8" r="6.2"/><path d="M8 7.2 L8 11.2"/><circle cx="8" cy="4.9" r="0.4" fill="currentColor"/></svg>"#),
    ("rf-ok", r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="8" cy="8" r="6.2"/><path d="M5.2 8.3 L7.2 10.3 L10.9 6"/></svg>"#),
    ("rf-warn", r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M8 2.2 L14.2 13.2 L1.8 13.2 Z"/><path d="M8 6.5 L8 9.4"/><circle cx="8" cy="11.3" r="0.4" fill="currentColor"/></svg>"#),
    ("rf-error", r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><circle cx="8" cy="8" r="6.2"/><path d="M5.8 5.8 L10.2 10.2 M10.2 5.8 L5.8 10.2"/></svg>"#),
];

/// The names of the icons the widgets use (`rf-check`, `rf-down`, ...). An
/// app can register its own picture under one of them with `ui.add_svg`
/// after `register`: the widgets then show it, fitted into their icon slots.
pub fn icon_names() -> impl Iterator<Item = &'static str> {
    ICONS.iter().map(|(name, _)| *name)
}

/// Register the node types and icons of the basic widgets and of the
/// groups on top of them (tree-view, property-grid, pickers). The crate's
/// [`crate::register`] calls it.
///
/// Everything a widget type always has (its handlers, cursor, role, the
/// styles its parts need) is a default of the type, so the nodes carry only
/// what differs, and stylesheets can still change the styles.
pub(crate) fn register(ui: &mut Ui) -> Result<(), Error> {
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
    let hidden = [("display", "none")];
    // the defaults of a widget that takes keys and shows a tooltip
    let widget = |role: &'static str, cursor: &'static str| [("on-key", action::KEY), ("on-hover", action::TIP), ("role", role), ("cursor", cursor)];
    let row = [("flex-direction", "row"), ("align-items", "center")];
    let both = |a: &[(&'static str, &'static str)], b: &[(&'static str, &'static str)]| [a, b].concat();
    use crate::tree::{rules, validate_prop as validate};

    add_type(ctx, "button", "box", "A clickable box. Like box, plus a tooltip.",
        // a button is a Tab stop like an HTML button, also without on-click
        // (disabled ones are left out: they take no pointer and no focus)
        &[("on-hover", action::TIP), ("role", "button"), ("cursor", "pointer"), ("focusable", "true"), row[0], row[1]],
        with(tip(), vec![s("group", "In a toolbar: buttons with the same group are exclusive, one of them is checked.")]))?;

    // select
    add_type(ctx, "select", "box", "A drop-down list: shows the chosen option; a click opens the list.",
        &both(&widget("combobox", "pointer"), &[("on-click", action::SELECT), row[0], row[1]]),
        with(with(vec![s("value", "The value of the chosen option."), s("placeholder", "Shown when no option has the value."), change()], tip()), rules("Form validation: an option must be chosen.")))?;
    add_type(ctx, "option", "text", "One choice of a select. Its text is shown; `value` is what the select stores.", &hidden, vec![s("value", "Stored in the select when chosen. Default: the text.")])?;
    add_type(ctx, "select-text", "text", "The chosen option's text inside a select. Made by the widget.", &[("pointer-events", "none"), ("flex-grow", "1")], vec![])?;

    // menus
    add_type(ctx, "menu-bar", "box", "A row of menus (File, Edit, ...).", &[("role", "menubar"), row[0], row[1]], vec![])?;
    add_type(ctx, "menu", "box", "A menu title in a menu-bar; a click opens its menu-items.",
        &[("on-click", action::MENU), ("on-hover", action::MENU), ("on-key", action::KEY), ("role", "menuitem"), ("cursor", "pointer"), row[0], row[1]],
        vec![s("title", "Text of the menu title."), s("title-key", "Language key of the title.")])?;
    add_type(ctx, "menu-title", "text", "The title text of a menu. Made by the widget.", &[("pointer-events", "none")], vec![])?;
    add_type(ctx, "menu-item", "text", "An entry of a menu or context-menu. Its on-click action is sent when it is chosen.", &hidden,
        vec![s("shortcut", "Shortcut text shown on the right, like 'Ctrl+S'. Several, separated by commas, all work; the first is shown.")])?;
    add_type(ctx, "menu-separator", "box", "A line between menu-items.", &hidden, vec![])?;
    add_type(ctx, "context-menu", "box", "Menu-items the app opens at a point with Widgets::open_context_menu.", &hidden, vec![])?;

    // checkbox and toggle
    let default = || vec![prop("default", Kind::Bool, false, "The box is checked by default (set it in markup with checked, as HTML marks a box that is checked at first): matches :default.")];
    let check_props = || with(with(with(with(label(), vec![change()]), tip()), rules("Form validation: it must be checked (to accept terms).")), default());
    add_type(ctx, "checkbox", "box", "A box with a check mark. `checked` is its state.", &both(&widget("checkbox", "pointer"), &[("on-click", action::CHECK), row[0], row[1]]), check_props())?;
    add_type(ctx, "toggle", "box", "An on/off switch. `checked` is its state.", &both(&widget("switch", "pointer"), &[("on-click", action::CHECK), row[0], row[1]]), check_props())?;
    add_type(ctx, "check-box", "box", "The box of a checkbox. Made by the widget.", &[("pointer-events", "none"), ("flex-shrink", "0"), ("justify-content", "center"), ("align-items", "center"), ("width", "14"), ("height", "14")], vec![])?;
    add_type(ctx, "toggle-track", "box", "The track of a toggle. Made by the widget.", &[("pointer-events", "none"), ("flex-shrink", "0"), ("width", "26"), ("height", "14")], vec![])?;
    add_type(ctx, "toggle-knob", "box", "The knob of a toggle; move it with `toggle:checked toggle-knob { left: ... }`. Made by the widget.", &[("position", "absolute"), ("top", "0"), ("left", "0"), ("width", "14"), ("height", "14")], vec![])?;
    add_type(ctx, "check-label", "text", "The text of a checkbox or toggle. Made by the widget.", &[], vec![])?;

    // slider
    add_type(ctx, "slider", "box", "A horizontal slider: drag the thumb or click the track.",
        &both(&widget("slider", "pointer"), &[("on-press", action::SLIDER), ("on-drag", action::SLIDER), ("height", "14"), row[0], row[1]]),
        with(vec![f("value", 0.0, "The value, from min to max."), f("min", 0.0, "Smallest value."), f("max", 1.0, "Largest value."), f("step", 0.0, "Values snap to min + n * step. 0: no snapping."), change()], tip()))?;
    add_type(ctx, "slider-track", "box", "The line of a slider. Made by the widget.", &[("pointer-events", "none"), ("flex-grow", "1"), ("height", "4")], vec![])?;
    add_type(ctx, "slider-fill", "box", "The part of the track left of the thumb. Made by the widget.", &[("position", "absolute"), ("left", "0"), ("top", "0"), ("bottom", "0")], vec![])?;
    add_type(ctx, "slider-rail", "box", "Where the thumb moves: the slider's content box without the thumb's width at the right. Made by the widget.", &[("pointer-events", "none"), ("position", "absolute"), ("left", "0"), ("top", "0"), ("bottom", "0"), ("right", "14")], vec![])?;
    add_type(ctx, "slider-thumb", "box", "The knob of a slider. Made by the widget.", &[("position", "absolute"), ("top", "0"), ("bottom", "0"), ("width", "14")], vec![])?;

    // time ruler
    add_type(ctx, "time-ruler", "box", "The header of a timeline with time codes: press or drag to scrub.",
        &both(&widget("slider", "default"), &[("on-press", action::RULER), ("on-drag", action::RULER), ("height", "22"), ("flex-shrink", "0"), ("overflow", "hidden")]),
        with(vec![
            f("value", 1.0, "The current frame."),
            f("start", 1.0, "The frame at the left edge."),
            f("end", 250.0, "The frame at the right edge."),
            f("min", -f64::MAX, "The first frame of the timeline: no ticks and no scrubbing before it."),
            f("max", f64::MAX, "The last frame of the timeline."),
            f("fps", 24.0, "Frames per second, for time codes."),
            s("format", "'frames' (frame numbers), 'timecode' (MM:SS:FF), 'short' (05f, 01:00f) or 'time' (250 µs, 1.5 ms, 2 s; a frame is 1/fps seconds)."),
            f("label-room", ruler::LABEL_ROOM, "Pixels a time code needs: the next one starts after this. A stylesheet can set it (with a larger font)."),
            f("tick-room", ruler::MINOR_ROOM, "Smallest room between two minor ticks in pixels. A stylesheet can set it."),
            s("ticks-key", "What the ticks were made for. Made by the widget."),
            f("ticks-from", 0.0, "The first frame the ticks box covers. Made by the widget."),
            f("ticks-to", 0.0, "The last frame the ticks box covers. Made by the widget."),
            change(),
        ], tip()))?;
    add_type(ctx, "ruler-ticks", "box", "Holds the ticks and labels of a time-ruler. Made by the widget.",
        &[("pointer-events", "none"), ("position", "absolute"), ("left", "0"), ("width", "100%"), ("top", "0"), ("bottom", "0"), ("role", "none")], vec![])?;
    add_type(ctx, "ruler-tick", "box", "A tick of a time-ruler; `.major` ones have a label. Made by the widget.",
        &[("position", "absolute"), ("bottom", "0"), ("width", "1"), ("height", "4")], vec![])?;
    add_type(ctx, "ruler-label", "text", "A time code of a time-ruler. Made by the widget.",
        &[("position", "absolute"), ("top", "3"), ("white-space", "nowrap"), ("role", "none")], vec![])?;
    add_type(ctx, "ruler-badge", "text", "The current frame on a time-ruler. Made by the widget.",
        &[("pointer-events", "none"), ("position", "absolute"), ("top", "3"), ("height", "16"), ("text-align", "center"), ("white-space", "nowrap"), ("role", "none")], vec![])?;

    // number field
    add_type(ctx, "number-field", "box", "A number: drag left/right to change it (Shift: fine), click to type, arrows step it.",
        &both(&widget("spinbutton", "ew-resize"), &[("on-click", action::NUMBER), ("on-drag", action::NUMBER), row[0], row[1], ("overflow", "hidden")]),
        with(with(vec![
            f("value", 0.0, "The value."),
            f("min", -f64::MAX, "Smallest value."),
            f("max", f64::MAX, "Largest value."),
            f("step", 0.1, "Change per arrow click or key press."),
            f("speed", 0.0, "Change per pixel of dragging. 0: step / 4."),
            prop("precision", Kind::Int, 3, "Digits after the point. -1: as many as the value needs (5, 0.25), as a web page's number input."),
            s("unit", "Text after the number, like '°' or ' m'."),
            s("written", "The value as it was written ('2.50'). When it is a number, the field shows this text in place of the formatted value. The HTML preset sets it from an input's `value`, and typing sets it when `precision` is -1, as a web page's number input keeps the text. A step, a drag or a new `value` clears it."),
            prop("readonly", Kind::Bool, false, "Like a readonly input: the number shows, and its text can be selected and copied, but the user cannot change it (no dragging, typing, arrows or keys)."),
            prop("focus-host", Kind::Bool, true, "The field keeps :focus and :focus-visible while its number is typed in (its `number-editor` part matches no :focus rule)."),
            change(),
            validate(),
        ], label()), tip()))?;
    // the field itself is the spin button; the arrows repeat what the keys do
    add_type(ctx, "number-arrow", "box", "An arrow at one end of a number-field, in a room of its own (the text never lies under it). Made by the widget.",
        &[("on-click", action::NUMBER_STEP), ("focusable", "false"), ("cursor", "pointer"), ("role", "none"), ("flex-shrink", "0"), ("align-self", "stretch"), ("width", "14"), ("justify-content", "center"), ("align-items", "center")], vec![])?;
    add_type(ctx, "number-label", "text", "The text of a number-field. Made by the widget.", &[("pointer-events", "none"), ("flex-shrink", "0"), ("white-space", "nowrap")], vec![])?;
    add_type(ctx, "number-value", "text", "The shown number. It gets narrower before the arrows and the label do, and ends with an ellipsis. Made by the widget.",
        &[("pointer-events", "none"), ("flex-grow", "1"), ("min-width", "0"), ("overflow", "hidden"), ("text-overflow", "ellipsis"), ("text-align", "center"), ("white-space", "nowrap")], vec![])?;
    add_type(ctx, "number-editor", "input", "The text field for typing a number. Made by the widget.", &[("on-submit", action::NUMBER_SUBMIT), ("focusable", "false"), ("display", "none"), ("flex-grow", "1"), ("cursor", "text")], vec![])?;

    // color picker (the `pickers` feature)
    #[cfg(feature = "pickers")]
    {
        add_type(ctx, "color-picker", "box", "A color swatch; a click opens a picker (saturation/value square, hue strip, hex field).",
            &both(&widget("button", "pointer"), &[("on-click", action::COLOR), ("flex-direction", "row")]),
            with(vec![prop("value", Kind::Color, Value::Color(0xFF80_8080), "The color."), change()], tip()))?;
        // (its own width: a picker with no width set, in a row or a toolbar,
        // keeps a swatch that shows the color, as `<input type=color>` does)
        add_type(ctx, "color-swatch", "box", "Shows the color of a color-picker. Made by the widget.", &[("pointer-events", "none"), ("flex-grow", "1"), ("min-width", "24")], vec![])?;
        add_type(ctx, "color-sv", "box", "The saturation (x) / value (y) square of the picker. Made by the widget.", &[("on-press", action::COLOR_SV), ("on-drag", action::COLOR_SV), ("flex-direction", "row"), ("overflow", "hidden"), ("cursor", "crosshair"), ("width", "160"), ("height", "120")], vec![])?;
        add_type(ctx, "color-hue", "box", "The hue strip of the picker. Made by the widget.", &[("on-press", action::COLOR_HUE), ("on-drag", action::COLOR_HUE), ("flex-direction", "column"), ("cursor", "crosshair"), ("width", "16")], vec![])?;
        add_type(ctx, "color-cursor", "box", "Marks the picked point. Made by the widget.", &[("position", "absolute"), ("pointer-events", "none")], vec![])?;
        add_type(ctx, "color-hex", "input", "The hex field of the picker. Made by the widget.", &[("on-change", action::COLOR_HEX), ("on-submit", action::COLOR_HEX)], vec![])?;
    }

    // popups and tooltips
    add_type(ctx, "popup", "box", "A list or panel on top of everything (select lists, menus, the color picker). Made by the widgets.",
        &[("position", "absolute"), ("top-layer", "true"), ("flex-direction", "column"), ("on-dismiss", action::DISMISS), ("on-key", action::KEY)], vec![])?;
    add_type(ctx, "popup-item", "box", "One row of a popup list. Made by the widgets.", &[("on-click", action::ITEM), ("cursor", "pointer"), ("on-hover", action::ITEM), row[0], row[1]], vec![])?;
    add_type(ctx, "popup-text", "text", "Text in a row of a popup list (the row is named by it). Made by the widgets.", &[], vec![])?;
    add_type(ctx, "popup-separator", "box", "A line between rows of a popup list. Made by the widgets.", &[("flex-shrink", "0")], vec![])?;
    add_type(ctx, "tooltip", "box", "A tooltip. Made by the widgets.", &[("position", "absolute"), ("top-layer", "true"), ("pointer-events", "none"), ("role", "tooltip")], vec![])?;
    property_grid::register(ctx)?; // property-grid
    tree_view::register(ctx)?;
    dialog::register(ctx)?;
    drawer::register(ctx)?;
    toast::register(ctx)?;
    combo::register(ctx)?;
    date_picker::register(ctx)?;
    time_picker::register(ctx)?;
    pack::register(ctx)?;
    #[cfg(feature = "code-editor")]
    code_find::register(ctx)?;
    overlay::register(ctx)?;
    // markup keeps the children of a tree-template for the rows
    #[cfg(feature = "tree-view")]
    {
        let template = type_id(ui, "tree-template")?;
        ui.add_template_type(template);
    }
    crate::sortable::register(ui.context_mut())?;
    crate::carousel::register(ui).map(drop)
}

/// The widget types that take part in input and syncing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WidgetKind {
    Select,
    Menu,
    Check,
    Slider,
    Number,
    Color,
    Ruler,
    Tree,
    /// A widget from another crate: its index in `Widgets::custom`.
    Custom(u32),
    Dialog,
    Drawer,
    Combo,
    Date,
    Time,
    /// A property-grid: its rows follow its schema (see property_grid).
    Grid,
    /// The second pack: toolbar, tabs, accordion, ... (see `pack`).
    Pack(pack::Kind),
}

/// Type ids and property atoms, looked up once.
#[derive(Clone, Copy)]
pub(crate) struct Names {
    pub select: TypeId,
    pub option: TypeId,
    pub select_text: TypeId,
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
    pub ruler: TypeId,
    pub ruler_ticks: TypeId,
    pub start: Atom,
    pub end: Atom,
    pub fps: Atom,
    pub format: Atom,
    pub label_room: Atom,
    pub tick_room: Atom,
    pub ticks_key: Atom,
    pub ticks_from: Atom,
    pub ticks_to: Atom,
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
    pub written: Atom,
    pub readonly: Atom,
    pub placeholder: Atom,
    pub title: Atom,
    pub title_key: Atom,
    pub tooltip: Atom,
    pub tooltip_key: Atom,
    pub shortcut: Atom,
    pub tree: tree_view::TreeNames,
    pub dialog: dialog::DialogNames,
    pub combo: combo::ComboNames,
    pub date: date_picker::DateNames,
    pub time: time_picker::TimeNames,
    pub grid: property_grid::GridNames,
    pub pack: pack::PackNames,
}

impl Names {
    pub(crate) fn new(ui: &Ui) -> Result<Names, Error> {
        let ty = |name| type_id(ui, name);
        let a = |name| ui.context().intern(name);
        Ok(Names {
            select: ty("select")?,
            option: ty("option")?,
            select_text: ty("select-text")?,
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
            ruler: ty("time-ruler")?,
            ruler_ticks: ty("ruler-ticks")?,
            start: a("start"),
            end: a("end"),
            fps: a("fps"),
            format: a("format"),
            label_room: a("label-room"),
            tick_room: a("tick-room"),
            ticks_key: a("ticks-key"),
            ticks_from: a("ticks-from"),
            ticks_to: a("ticks-to"),
            number: ty("number-field")?,
            number_arrow: ty("number-arrow")?,
            // (none without the `pickers` feature)
            color: type_id(ui, "color-picker").unwrap_or(crate::off::NO_TYPE),
            color_swatch: type_id(ui, "color-swatch").unwrap_or(crate::off::NO_TYPE),
            value: a("value"),
            min: a("min"),
            max: a("max"),
            step: a("step"),
            speed: a("speed"),
            precision: a("precision"),
            readonly: a("readonly"),
            unit: a("unit"),
            written: a("written"),
            placeholder: a("placeholder"),
            title: a("title"),
            title_key: a("title-key"),
            tooltip: a("tooltip"),
            tooltip_key: a("tooltip-key"),
            shortcut: a("shortcut"),
            tree: tree_view::TreeNames::new(ui)?,
            dialog: dialog::DialogNames::new(ui)?,
            combo: combo::ComboNames::new(ui)?,
            date: date_picker::DateNames::new(ui)?,
            time: time_picker::TimeNames::new(ui)?,
            grid: property_grid::GridNames::new(ui)?,
            pack: pack::PackNames::new(ui)?,
        })
    }

    /// Which widget a node of type `ty` is.
    pub(crate) fn kind(&self, ty: TypeId) -> Option<WidgetKind> {
        Some(match ty {
            t if t == self.select => WidgetKind::Select,
            t if t == self.menu => WidgetKind::Menu,
            t if t == self.checkbox || t == self.toggle => WidgetKind::Check,
            t if t == self.slider => WidgetKind::Slider,
            t if t == self.number => WidgetKind::Number,
            t if t == self.color => WidgetKind::Color,
            t if t == self.ruler => WidgetKind::Ruler,
            t if t == self.tree.view => WidgetKind::Tree,
            t if t == self.dialog.dialog => WidgetKind::Dialog,
            t if t == self.dialog.drawer.drawer => WidgetKind::Drawer,
            t if t == self.combo.combo => WidgetKind::Combo,
            t if t == self.date.picker => WidgetKind::Date,
            t if t == self.time.picker => WidgetKind::Time,
            t if t == self.grid.grid => WidgetKind::Grid,
            t => WidgetKind::Pack(self.pack.kind(t)?),
        })
    }

}

/// Brings the parts of built-in widgets in line with their properties
/// (see [`Widgets::sync`]) and does nothing else. Unlike a second
/// [`Widgets`] in the same UI, it takes over no tree-view or
/// property-grid and so never touches the first one's nodes. Use it in a
/// crate that only needs to sync a few nodes (a ruler's ticks).
pub struct Syncer {
    n: Names,
}

impl Syncer {
    /// A syncer for the widget types registered in `ui`.
    pub fn new(ui: &mut Ui) -> Result<Syncer, Error> {
        Ok(Syncer { n: Names::new(ui)? })
    }

    /// Sync one widget now. Nodes of other types are left alone.
    pub fn sync(&self, ui: &mut Ui, node: NodeId) -> Result<(), Error> {
        match crate::tree::type_of(ui, node).and_then(|ty| self.n.kind(ty)) {
            Some(kind) => parts::sync(ui, &self.n, node, kind),
            None => Ok(()),
        }
    }
}

/// Where a popup goes.
#[derive(Clone, Copy, Debug)]
pub enum Anchor {
    /// Under this rect (above it if there is no room below).
    Below(Rect),
    /// Right of this rect, centered on it (left of it if there is no room).
    Side(Rect),
    /// At a point (moved left / up if there is no room).
    Point(f32, f32),
    /// Right of this rect with the top edges level (left of it if there is
    /// no room): a submenu next to the row that opened it.
    Submenu(Rect),
}

/// What an open popup shows.
pub(crate) enum PopupBody {
    List(list::List),
    Color(color_popup::Picker),
    /// Filled by a composite widget: its keys and actions go to the owner.
    Custom,
    Calendar(date_picker::Calendar),
}

/// The open popup. Only one is open at a time.
pub(crate) struct Popup {
    pub node: NodeId,
    /// The select, menu, context-menu or color-picker that opened it.
    pub owner: NodeId,
    /// Gets the focus back when the popup closes with the focus inside.
    pub back: Option<NodeId>,
    pub anchor: Anchor,
    pub placed: bool,
    pub body: PopupBody,
}

/// All widgets of one UI: the open popup, a running drag, the field being
/// typed in, the tooltip, and the actions to give to the app.
pub struct Widgets {
    /// Shared with the watch in the UI (see [`Watch`]).
    link: Arc<Link>,
    pub(crate) n: Names,
    pub(crate) popup: Option<Popup>,
    /// The open submenus of the open menu, outermost first. Each one is a
    /// popup node inside the one before it.
    pub(crate) subs: Vec<list::Sub>,
    pub(crate) drag: Option<number::Drag>,
    /// The number-field being typed in.
    pub(crate) edit: Option<NodeId>,
    pub(crate) tip: tooltip::Tip,
    /// A press that closed the popup of this node: its click must not open it again.
    pub(crate) suppress: Option<NodeId>,
    /// Actions for the app (changes, menu items).
    pub(crate) out: Vec<Action>,
    /// `paint_version` after the last sync: no change, no work.
    seen: u64,
    /// The language at the last sync: numbers are written its way.
    lang: Option<String>,
    /// The time rulers (their ticks follow their width).
    pub(crate) rulers: Vec<NodeId>,
    /// What each ruler's parts were made for last (`rulers_frame`).
    pub(crate) rulers_seen: Vec<(NodeId, ruler::RulerKey)>,
    /// The tree-views: their models and pooled rows.
    pub(crate) trees: Vec<tree_view::TreeView>,
    /// The tree-view whose row is being renamed.
    pub(crate) rename: Option<NodeId>,
    /// Composite widgets from other crates (composite.rs). Empty for most UIs.
    pub(crate) custom: composite::Registry,
    /// Open and closing dialogs, oldest first.
    pub(crate) dialogs: Vec<dialog::OpenDialog>,
    pub(crate) toasts: toast::Toasts,
    /// The combo-box or date-picker whose field is typed in: its text is
    /// kept when the field loses the focus.
    pub(crate) field: Option<NodeId>,
    /// A first digit typed in a time-picker field: (field, digit, time).
    pub(crate) time_typed: Option<(NodeId, u32, f64)>,
    /// The property grids: their rows and values.
    pub(crate) prop_grids: Vec<property_grid::PropertyGrid>,
    /// The change a user is making in a property grid (a drag, typing).
    pub(crate) gesture: property_grid::Gesture,
    /// The open cell editor of a data-grid.
    pub(crate) grid_edit: Option<crate::datagrid::GridEditor>, // data-grid
    /// The data-grids (their template cells follow input and frames).
    pub(crate) data_grids: Vec<NodeId>,
    data_grid_ty: Option<TypeId>,
    carousel_ty: Option<TypeId>,
    /// State of the second pack (overflow, debounce, roving focus).
    pub(crate) pack: pack::State,
    /// The edit menu of text fields and code editors (edit_menu.rs).
    pub(crate) edit_menu: edit_menu::EditMenu,
    /// The item a sortable lifts, and the items that glide aside.
    pub(crate) sorting: crate::sortable::Sorting,
    sortable_ty: Option<TypeId>,
    /// The find bars of code editors (made at the first Ctrl+F).
    #[cfg(feature = "code-editor")]
    pub(crate) code_bars: Vec<code_find::FindBar>,
    /// The popups of native widgets in the top layer (overlay.rs).
    pub(crate) overlays: overlay::Overlays,
    /// Desktop autofill: the store and the suggestions that show.
    #[cfg(feature = "autofill")]
    pub(crate) autofill: autofill::State,
    /// The widgets in the tree, kept up to date from the changed nodes.
    known: Known,
    /// Who takes the tree's changes (`Context::take_changes`).
    reader: u64,
    /// Per node index: the round of `sync_changed` that looked at it.
    seen_at: Vec<u32>,
    round: u32,
}

/// The widgets in the tree (and data-grids, carousels and sortables), by slot.
#[derive(Default)]
struct Known {
    widgets: Vec<(NodeId, WidgetKind)>,
    data_grids: Vec<NodeId>,
    /// Carousels and sortables: their own `sync` makes their parts.
    carousels: Vec<NodeId>,
    /// Native widgets with popups in the top layer (overlay.rs).
    overlays: Vec<NodeId>,
}

impl Known {
    /// Note `id` (of type `ty`, widget `kind`) if it is one of them.
    /// `carousel` is the types whose own `sync` runs (carousel, sortable).
    fn add(&mut self, id: NodeId, ty: TypeId, kind: Option<WidgetKind>, data_grid: Option<TypeId>, carousel: [Option<TypeId>; 2], overlay: bool) {
        fn put<T>(list: &mut Vec<T>, id: NodeId, key: impl Fn(&T) -> NodeId, item: T) {
            // (by slot: a new node mostly goes at the end)
            match list.binary_search_by_key(&id.index(), |x| key(x).index()) {
                Ok(i) => list[i] = item,
                Err(i) => list.insert(i, item),
            }
        }
        if let Some(kind) = kind {
            put(&mut self.widgets, id, |w| w.0, (id, kind));
        }
        if Some(ty) == data_grid {
            put(&mut self.data_grids, id, |&n| n, id);
        }
        if carousel.contains(&Some(ty)) {
            put(&mut self.carousels, id, |&n| n, id);
        }
        if overlay {
            put(&mut self.overlays, id, |&n| n, id);
        }
    }

    fn retain(&mut self, alive: impl Fn(NodeId) -> bool) {
        self.widgets.retain(|w| alive(w.0));
        self.data_grids.retain(|&n| alive(n));
        self.carousels.retain(|&n| alive(n));
        self.overlays.retain(|&n| alive(n));
    }
}

impl Widgets {
    /// The one call that an app needs: put the widgets into `ui`
    /// ([`crate::install`]: the node types and the default look) and make
    /// the `Widgets` that runs them. Call it before or after the markup
    /// is loaded: the widgets that are in the tree get their parts now,
    /// and the ones that come later get them at the next update.
    ///
    /// ```
    /// use rf_widgets::{Widgets, WidgetsInfo};
    /// let mut ui = renderfi::Ui::new();
    /// let mut widgets = Widgets::install(&mut ui, &WidgetsInfo::default()).unwrap();
    /// let root = ui.load_markup(r#"<box><slider id="volume" max="100" value="50"/></box>"#).unwrap();
    /// ui.set_root(root).unwrap();
    /// ui.update(400.0, 100.0);
    /// widgets.frame(&mut ui);
    /// ```
    ///
    /// Then give the input to [`Widgets::input`] and call
    /// [`Widgets::frame`] after each update. Or move the widgets into the
    /// UI with [`Widgets::attach`]: then `Ui::input` and `Ui::update` do
    /// both.
    pub fn install(ui: &mut Ui, info: &crate::WidgetsInfo) -> Result<Widgets, Error> {
        crate::install(ui, info)?;
        Widgets::new(ui)
    }

    /// The widgets object for a UI that has the widget types already
    /// ([`crate::install`]). [`Widgets::install`] does both in one call.
    pub fn new(ui: &mut Ui) -> Result<Widgets, Error> {
        let link = Arc::new(Link::default());
        ui.add_hook(Box::new(Watch(link.clone())));
        let mut w = Widgets {
            link,
            n: Names::new(ui)?,
            popup: None,
            subs: Vec::new(),
            drag: None,
            edit: None,
            tip: tooltip::Tip::default(),
            suppress: None,
            out: Vec::new(),
            seen: u64::MAX,
            lang: ui.language().map(str::to_string),
            rulers: Vec::new(),
            rulers_seen: Vec::new(),
            trees: Vec::new(),
            rename: None,
            custom: composite::Registry::default(),
            dialogs: Vec::new(),
            toasts: toast::Toasts::default(),
            field: None,
            time_typed: None,
            prop_grids: Vec::new(),
            gesture: Default::default(),
            grid_edit: None, // data-grid
            data_grids: Vec::new(),
            data_grid_ty: crate::tree::type_id(ui, "data-grid").ok(),
            carousel_ty: crate::tree::type_id(ui, "carousel").ok(),
            pack: pack::State::default(),
            edit_menu: edit_menu::EditMenu::default(),
            sorting: Default::default(),
            sortable_ty: crate::tree::type_id(ui, "sortable").ok(),
            #[cfg(feature = "code-editor")]
            code_bars: Vec::new(),
            overlays: overlay::Overlays::default(),
            #[cfg(feature = "autofill")]
            autofill: autofill::State::default(),
            known: Known::default(),
            reader: next_reader(),
            seen_at: Vec::new(),
            round: 0,
        };
        // the code editor's popups go into the top layer
        #[cfg(feature = "code-editor")]
        if let Ok(ty) = crate::tree::type_id(ui, "code-editor") {
            w.overlays.sources.push((ty, crate::code::POPUPS));
        }
        w.hook_parts(ui);
        w.sync_all(ui);
        Ok(w)
    }

    /// New widgets get their parts at the start of the next update,
    /// before they are styled and laid out (`Ui::set_type_hook`): the
    /// first layout has them, not only a second one after `frame`.
    fn hook_parts(&self, ui: &mut Ui) {
        let n = self.n;
        let types: Vec<(TypeId, WidgetKind)> = ui.context().registry().ids().filter_map(|t| Some((t, n.kind(t)?))).collect();
        for (ty, kind) in types {
            // (these follow their models and their own code, in `frame`)
            if matches!(kind, WidgetKind::Tree | WidgetKind::Grid | WidgetKind::Custom(_)) {
                continue;
            }
            let hook: renderfi::TypeHook = std::sync::Arc::new(move |ui: &mut Ui, node: NodeId| {
                let r = parts::sync(ui, &n, node, kind);
                debug_assert!(r.is_ok(), "sync {kind:?}: {r:?}");
            });
            ui.set_type_hook(ty, Some(hook));
        }
    }

    // ---- events -----------------------------------------------------------

    /// Feed one input event to `Ui::input` and handle the widget actions
    /// it makes (keys reach the focused widget as `on-key` actions). Returns
    /// the actions for the app: the ones no widget took, and the widgets'
    /// own (value changes, chosen menu items).
    pub fn input(&mut self, ui: &mut Ui, event: Input) -> Vec<Action> {
        let mut out = self.input_unfiltered(ui, event);
        // the actions the widgets made for nodes of a sandboxed document
        // (a checkbox's `on-change`) go through the document's allowlist,
        // like the actions the core makes
        ui.filter_document_actions(&mut out);
        self.clean_out(ui);
        out
    }

    /// Drop from the waiting actions what a sandboxed document may not
    /// send (nothing to do, and no cost, while no document is loaded).
    fn clean_out(&mut self, ui: &mut Ui) {
        if !self.out.is_empty() {
            ui.filter_document_actions(&mut self.out);
        }
    }

    fn input_unfiltered(&mut self, ui: &mut Ui, event: Input) -> Vec<Action> {
        rf_trace::zone!("widgets.input");
        // (the watch in the UI lets the events of this call pass)
        let outer = self.link.inside.swap(true, Ordering::Relaxed);
        let out = self.input_inside(ui, event);
        self.link.inside.store(outer, Ordering::Relaxed);
        out
    }

    fn input_inside(&mut self, ui: &mut Ui, event: Input) -> Vec<Action> {
        let tab = matches!(event, Input::Key { key: Key::Tab, pressed: true, .. });
        let before = ui.focused();
        let mut out = self.input_event(ui, event);
        // Tab into a widget whose text is in an inner field: type there at once
        if tab && ui.focused() != before {
            self.enter_field(ui);
            out.append(&mut self.out);
        }
        out
    }

    fn input_event(&mut self, ui: &mut Ui, event: Input) -> Vec<Action> {
        // a wheel (or two fingers on a touchpad) up or down over a segmented
        // control that scrolls moves it sideways (a finger on a screen pans)
        let event = match event {
            Input::Scroll { dx, dy, source } if source != renderfi::ScrollSource::Touch => match radio::wheel_sideways(ui, &self.n, dx, dy) {
                Some((dx, dy)) => Input::Scroll { dx, dy, source },
                None => event,
            },
            Input::Wheel { dx, dy } => match radio::wheel_sideways(ui, &self.n, dx, dy) {
                Some((dx, dy)) => Input::Wheel { dx, dy },
                None => event,
            },
            _ => event,
        };
        // data-grid: Escape and Tab in a cell editor
        if let Some(out) = self.grid_pre_input(ui, &event) {
            return out;
        }
        match &event {
            // the find bar of a code editor: Enter, Escape, F3, Alt+C...
            #[cfg(feature = "code-editor")]
            Input::Key { key, pressed: true, mods } if !self.code_bars.is_empty() && self.popup.is_none() && self.code_bar_key(ui, key, *mods) => {
                return std::mem::take(&mut self.out);
            }
            // a press on a native widget's popup (a completion row): the
            // widget keeps the focus
            Input::PointerDown { x, y, button: renderfi::PointerButton::Primary, .. } if !self.overlays.shown.is_empty() && self.overlay_press(ui, *x, *y) => {
                return std::mem::take(&mut self.out);
            }
            // a press on the backdrop of a modal drawer closes it
            Input::PointerDown { x, y, .. } if self.drawer_backdrop_press(ui, *x, *y) => {
                return std::mem::take(&mut self.out);
            }
            // a press outside a dialog with closedby="any" closes it
            Input::PointerDown { x, y, .. } if self.dialog_outside_press(ui, *x, *y) => {
                return std::mem::take(&mut self.out);
            }
            Input::PointerDown { .. } => {
                self.suppress = None;
                self.tooltip_block(ui);
                self.gesture.pointer_down = true;
            }
            // Up and Down while typing in a property grid: the row above or below
            Input::Key { key, pressed: true, mods } if self.prop_edit_key(ui, key, *mods) => {
                self.prop_after_input(ui);
                return std::mem::take(&mut self.out);
            }
            Input::Key { key: Key::Escape, pressed: true, .. } if self.edit.is_some() || self.rename.is_some() => {
                // the core would only stop editing: throw the typed text away
                self.cancel_edit(ui);
                self.cancel_rename(ui);
                return std::mem::take(&mut self.out);
            }
            // a tree-view with a row template: Escape and Tab between the
            // tree and the widgets in its rows
            Input::Key { key: Key::Escape, pressed: true, .. } if self.popup.is_none() && ui.editing().is_none() && self.tree_escape(ui) => {
                return std::mem::take(&mut self.out);
            }
            Input::Key { key: Key::Tab, pressed: true, mods } if !mods.ctrl && self.tree_tab(ui, !mods.shift) => {
                return std::mem::take(&mut self.out);
            }
            // a data-grid's template cells: Escape and Tab between the grid and the widgets in its cells
            Input::Key { key: Key::Escape, pressed: true, .. } if self.popup.is_none() && ui.editing().is_none() && self.data_grid_escape(ui) => {
                return std::mem::take(&mut self.out);
            }
            Input::Key { key: Key::Tab, pressed: true, mods } if !mods.ctrl && self.data_grid_tab(ui, !mods.shift) => {
                return std::mem::take(&mut self.out);
            }
            // the suggestions of desktop autofill under the field typed in
            #[cfg(feature = "autofill")]
            Input::Key { key, pressed: true, mods } if self.autofill_key(ui, key, *mods) => {
                return std::mem::take(&mut self.out);
            }
            // keys of a combo-box, date-picker or dialog field being typed in
            Input::Key { key, pressed: true, .. } if self.edit.is_none() && self.field_key(ui, key) => {
                return std::mem::take(&mut self.out);
            }
            // menu-item shortcuts, while no text is typed, no popup is open
            // and no tree-view takes the letter for its type-ahead
            Input::Key { key, pressed: true, mods }
                if self.popup.is_none() && self.edit.is_none() && !self.wants_key(ui, key, *mods) && self.shortcut(ui, key, *mods) =>
            {
                return std::mem::take(&mut self.out);
            }
            _ => {}
        }
        let tab_from = matches!(event, Input::Key { key: Key::Tab, pressed: true, .. }).then(|| ui.focused());
        let tab_back = matches!(event, Input::Key { key: Key::Tab, pressed: true, mods } if mods.shift);
        // a press in a data-grid's template cell makes it the active cell
        let pressed = match event {
            Input::PointerDown { x, y, button: renderfi::PointerButton::Primary, .. } if !self.data_grids.is_empty() => ui.hit_test(x, y),
            _ => None,
        };
        // what the property grids need to know about the event
        let touch_down = matches!(event, Input::Pointer(p) if p.phase == renderfi::PointerPhase::Down && p.kind != renderfi::PointerKind::Mouse);
        let up = match event {
            Input::PointerUp { .. } => true,
            Input::Key { key: Key::Escape, pressed: true, .. } => {
                self.prop_escape(ui);
                false
            }
            _ => false,
        };
        let actions = ui.input(event);
        // a right click (or a pen's barrel button): the menus below
        let menu = ui.take_context_menu();
        if let Some(owner) = self.overlays.refocus.take()
            && ui.context().node(owner).is_some()
        {
            ui.focus(Some(owner));
        }
        self.pack_seen(ui, &actions);
        let mut rest: Vec<Action> = actions.into_iter().filter(|a| !self.handle_inside(ui, a)).collect();
        // a finger hovers from the moment it touches (the hover above
        // started its tooltip): no tooltip under a held finger, where a
        // long press opens the context menu
        if touch_down {
            self.tooltip_block(ui);
        }
        if let Some(before) = tab_from {
            self.tree_tab_landed(ui, before);
            self.data_grid_tab_landed(ui, before, !tab_back);
        }
        if let Some(hit) = pressed {
            self.data_grid_press(ui, hit);
        }
        // a click elsewhere or Tab ends typing in a number-field or a rename
        self.edit_ended(ui);
        self.rename_ended(ui);
        // what the user changed in a template row is in the model before
        // the app sees the actions; column headers follow the scrolling
        self.trees_after_input(ui);
        self.field_ended(ui);
        if let Some(m) = menu {
            self.asked_menu(ui, m, &rest);
        }
        self.gesture.pointer_down &= !up;
        self.prop_after_input(ui);
        self.grid_after_input(ui, &mut rest); // data-grid
        rest.append(&mut self.out);
        self.data_grids_after_input(ui, &mut rest);
        // desktop autofill: keep what was submitted, follow the field typed in
        #[cfg(feature = "autofill")]
        {
            self.autofill_after_input(ui, &rest);
            rest.append(&mut self.out);
        }
        rest
    }

    /// A key while a field is typed in: for a combo-box, a date-picker, or
    /// a dialog (Enter, Escape). True if used.
    fn field_key(&mut self, ui: &mut Ui, key: &Key) -> bool {
        let Some(input) = ui.editing() else { return false };
        let used = if is(ui, input, self.n.combo.input) {
            self.combo_key(ui, input, key)
        } else if is(ui, input, self.n.date.input) {
            self.date_key(ui, input, key)
        } else {
            false
        };
        used || self.dialog_field_key(ui, key)
    }

    /// The field of a combo-box or date-picker lost the focus: keep its
    /// text. Not while the focus is in its popup (a click on a row).
    /// Returns true if it ended.
    fn field_ended(&mut self, ui: &mut Ui) -> bool {
        let Some(owner) = self.field else { return false };
        let input = crate::tree::children(ui, owner).first().copied();
        if input.is_some() && ui.editing() == input {
            return false;
        }
        let in_popup = self.popup.as_ref().is_some_and(|p| p.owner == owner && ui.focused().is_some_and(|f| inside(ui, f, p.node)));
        if in_popup || input.is_none() {
            self.field = input.and(in_popup.then_some(owner));
            return false;
        }
        self.field = None;
        let r = match self.n.kind(crate::tree::type_of(ui, owner).unwrap_or(TypeId(0))) {
            Some(WidgetKind::Combo) => self.combo_left(ui, owner),
            Some(WidgetKind::Date) => self.date_commit(ui, owner),
            _ => Ok(()),
        };
        debug_assert!(r.is_ok(), "field ended: {r:?}");
        true
    }

    /// True if the focused widget takes this key itself, so the app should
    /// not use it as a shortcut: every key while text is typed, plain
    /// letters while a tree-view has the focus (type-ahead), and the keys
    /// that start a number while a number-field has it.
    pub fn wants_key(&self, ui: &Ui, key: &Key, mods: renderfi::Modifiers) -> bool {
        let letter = matches!(key, Key::Char(c) if !c.is_control() && *c != ' ') && !mods.ctrl && !mods.alt && !mods.logo && !mods.shift;
        // data-grid: letters start an edit; copy, paste and friends are the
        // grid's or the focused code editor's
        let grid = letter && self.grid_focused(ui);
        let editor = ui.focused().is_some_and(|f| ui.is_editable(f)) || self.grid_focused(ui);
        let edit = editor && ui.edit_command_of(key, mods).is_some();
        let number = ui.focused().is_some_and(|f| self.starts_number(ui, f, key, mods));
        ui.takes_text() || (letter && self.tree_focused(ui)) || grid || edit || number || self.composite_wants_key(ui, key, mods)
    }

    /// The actions the widgets made since the last call (only needed when
    /// you call [`Widgets::handle`] yourself instead of [`Widgets::input`]).
    pub fn take_actions(&mut self) -> Vec<Action> {
        std::mem::take(&mut self.out)
    }

    /// Actions that did not come from [`Widgets::input`] (a screen reader's
    /// click, `Ui::activate`): the widgets handle theirs, and the rest
    /// comes back with the actions the widgets made (a checkbox's
    /// `on-change`).
    pub fn handle_all(&mut self, ui: &mut Ui, actions: Vec<Action>) -> Vec<Action> {
        // the app gives them by hand: they are not ones the watch must keep
        if self.link.waiting.load(Ordering::Relaxed) {
            for a in &actions {
                self.link.forget(a);
            }
        }
        let mut rest: Vec<Action> = actions.into_iter().filter(|a| !self.handle_inside(ui, a)).collect();
        rest.append(&mut self.out);
        ui.filter_document_actions(&mut rest); // (see `input`)
        rest
    }

    /// Handle an action from `Ui::input`. Returns true if it was a widget
    /// action; the app should then ignore it.
    pub fn handle(&mut self, ui: &mut Ui, a: &Action) -> bool {
        // the app gives it by hand: it is not one the watch must keep
        if self.link.waiting.load(Ordering::Relaxed) {
            self.link.forget(a);
        }
        self.handle_inside(ui, a)
    }

    fn handle_inside(&mut self, ui: &mut Ui, a: &Action) -> bool {
        if !a.name.starts_with(ACTION_PREFIX) {
            return false;
        }
        let r = match (&*a.name, a.event) {
            (action::DISMISS, "dismiss") => {
                self.dismiss(ui, a);
                Ok(())
            }
            (action::KEY, "key") => {
                if let Some(key) = &a.key {
                    self.key_at(ui, a.node, key, a.mods);
                }
                Ok(())
            }
            // a screen reader sets a value (rf-access sends it to the on-key handler)
            (action::KEY, "set-value") => self.set_value_for_access(ui, a),
            (action::TIP, _) => {
                self.tooltip_hover(ui);
                Ok(())
            }
            (action::ITEM, "click") => self.choose_row(ui, a.node),
            (action::ITEM, "enter") => self.item_hover(ui, a.node),
            (action::SELECT | action::MENU | action::COLOR, "click") if self.suppress.take() == Some(a.node) => Ok(()),
            (action::SELECT, "click") => self.open_select(ui, a.node),
            (action::MENU, "click") => self.open_menu(ui, a.node),
            (action::MENU, "enter") => self.menu_hover(ui, a.node),
            (action::COLOR, "click") => self.open_color(ui, a.node),
            #[cfg(all(feature = "code-editor", feature = "pickers"))]
            (crate::code::COLOR_ACTION, "emit") => self.open_code_color(ui, a.node),
            #[cfg(feature = "code-editor")]
            (crate::code::FIND_ACTION, "emit") => self.code_find_action(ui, a),
            #[cfg(feature = "code-editor")]
            (code_find::INPUT | code_find::GOTO | code_find::BUTTON, _) => self.code_find_input(ui, a),
            (action::CHECK, "click") => self.toggle_check(ui, a.node),
            (action::SLIDER, "press") if a.button == renderfi::PointerButton::Primary => self.slide(ui, a),
            (action::SLIDER, "drag-start" | "drag" | "drag-end") => self.slide(ui, a),
            (action::RULER, "press") if a.button == renderfi::PointerButton::Primary => self.scrub(ui, a),
            (action::RULER, "drag-start" | "drag" | "drag-end") => self.scrub(ui, a),
            (action::NUMBER, "click") => self.start_edit(ui, a.node),
            (action::NUMBER, _) => self.number_drag(ui, a),
            (action::NUMBER_STEP, "click") => self.number_arrow(ui, a.node),
            (action::NUMBER_SUBMIT, "submit") => self.submit_edit(ui),
            (action::COLOR_SV | action::COLOR_HUE, "press") if a.button == renderfi::PointerButton::Primary => self.color_pick(ui, a),
            (action::COLOR_SV | action::COLOR_HUE, "drag-start" | "drag" | "drag-end") => self.color_pick(ui, a),
            (action::COLOR_HEX, "change" | "submit") => self.color_hex(ui, a),
            (action::TREE, _) => self.tree_pointer(ui, a),
            (action::TREE_RENAME, "submit") => self.commit_rename(ui),
            (action::TREE_COLUMN, "click") => self.tree_column_sort(ui, a),
            (action::TREE_GRIP, "drag-start" | "drag") => self.tree_column_resize(ui, a),
            (action::DIALOG_BUTTON | action::DIALOG_CLOSE, "click") | (action::DIALOG_SUBMIT, "submit") => self.dialog_action(ui, a),
            (action::DIALOG_DRAG, "drag-start" | "drag" | "drag-end") => self.dialog_action(ui, a),
            (action::DRAWER_DRAG, "pan-start" | "pan" | "pan-end" | "pan-cancel") => self.drawer_drag(ui, a),
            (crate::sortable::action::ITEM | crate::sortable::action::LIST | crate::sortable::action::KEY, _) => self.sort_action(ui, a),
            (action::TOAST | action::TOAST_ACTION | action::TOAST_CLOSE | action::TOAST_CLEAR | action::TOAST_LESS, _) => {
                self.toast_input(ui, a);
                Ok(())
            }
            (action::COMBO_INPUT, "change") => self.combo_typed(ui, a.node),
            // a press on the arrow or button closed the list: the click must not open it again
            (action::COMBO_ARROW | action::DATE_BUTTON, "click") if self.suppress.is_some() && self.suppress == crate::tree::parent(ui, a.node) => {
                self.suppress = None;
                Ok(())
            }
            (action::COMBO_ARROW, "click") => self.combo_arrow(ui, a.node),
            (action::DATE_BUTTON, "click") => self.date_button(ui, a.node),
            (action::DATE_INPUT, "submit" | "change") => self.date_typed(ui, a.node, a.event == "submit"),
            (action::CALENDAR, "click") => self.calendar_click(ui, a.node),
            (name, _) if name.starts_with(action::PROP) => self.prop_action(ui, a),
            (crate::datagrid::INTERNAL_ACTION | crate::datagrid::EDITOR_SUBMIT, _) => self.grid_action(ui, a), // data-grid
            (name, _) if pack::action::ALL.contains(&name) => self.pack_action(ui, a),
            // any other name: a composite widget's own action
            _ => self.composite_action(ui, a),
        };
        debug_assert!(r.is_ok(), "widget action {}/{}: {r:?}", a.name, a.event);
        self.clean_out(ui); // (see `input`)
        true
    }

    /// A key for the open popup, the number-field being typed in (Escape),
    /// or the focused widget. Returns true if a widget used it.
    /// [`Widgets::input`] needs no call to this: keys come as `on-key` actions.
    pub fn key(&mut self, ui: &mut Ui, key: &Key) -> bool {
        if self.popup.is_none() && self.edit.is_some() {
            if *key == Key::Escape {
                self.cancel_edit(ui);
                return true;
            }
            return false;
        }
        match self.popup.as_ref().map(|p| p.node).or(ui.focused()) {
            Some(node) => self.key_at(ui, node, key, renderfi::Modifiers::default()),
            None => false,
        }
    }

    /// A key from `node` (the focused node, or the node of an on-key
    /// action): for the open popup if `node` is in it, else for the widget
    /// at or above `node`. Returns true if a widget used it.
    fn key_at(&mut self, ui: &mut Ui, node: NodeId, key: &Key, mods: renderfi::Modifiers) -> bool {
        if self.popup.as_ref().is_some_and(|p| inside(ui, node, p.node)) {
            return self.popup_key(ui, key, mods);
        }
        // property-grid: Up and Down go from row to row, also from inside an editor
        if let Some(used) = self.prop_key(ui, ui.focused().unwrap_or(node), key, mods) {
            return used;
        }
        let Some((node, kind)) = self.widget_of(ui, node) else { return false };
        // a key no widget inside a dialog takes goes to the dialog (Enter, Escape)
        let used = self.widget_key(ui, node, kind, key, mods);
        match self.dialog_of(ui, node) {
            Some(dialog) if !used && !matches!(kind, WidgetKind::Dialog | WidgetKind::Drawer) => self.dialog_key(ui, dialog, key).unwrap_or(false),
            _ => used,
        }
    }

    /// A new value from a screen reader for a slider or number field:
    /// snapped, shown, and `on-change` sent, as when the user drags.
    fn set_value_for_access(&mut self, ui: &mut Ui, a: &Action) -> Result<(), Error> {
        let renderfi::Value::Float(v) = a.payload else { return Ok(()) };
        match self.widget_of(ui, a.node) {
            Some((node, WidgetKind::Slider)) => self.set_slider(ui, node, v),
            Some((node, WidgetKind::Number)) => self.set_number(ui, node, v),
            _ => Ok(()),
        }
    }

    /// A key for the widget `node` of this kind. Returns true if used.
    fn widget_key(&mut self, ui: &mut Ui, node: NodeId, kind: WidgetKind, key: &Key, mods: renderfi::Modifiers) -> bool {
        let enter = matches!(key, Key::Enter | Key::Char(' '));
        let r = match kind {
            WidgetKind::Select => self.select_key(ui, node, key),
            WidgetKind::Menu if enter || *key == Key::Down => self.open_menu(ui, node).map(|_| true),
            WidgetKind::Check if enter => self.toggle_check(ui, node).map(|_| true),
            WidgetKind::Color if enter => self.open_color(ui, node).map(|_| true),
            WidgetKind::Slider => self.slider_key(ui, node, key),
            WidgetKind::Number => self.number_key(ui, node, key, mods),
            WidgetKind::Ruler => self.ruler_key(ui, node, key),
            WidgetKind::Tree => self.tree_key(ui, node, key, mods),
            WidgetKind::Custom(i) => self.composite_call(ui, i, node, |w, cx| w.key(cx, key, mods)).unwrap_or(Ok(false)),
            WidgetKind::Dialog | WidgetKind::Drawer => self.dialog_key(ui, node, key),
            WidgetKind::Time => self.time_key(ui, node, key),
            WidgetKind::Pack(k) => self.pack_key(ui, node, k, key),
            WidgetKind::Menu | WidgetKind::Check | WidgetKind::Color | WidgetKind::Combo | WidgetKind::Date | WidgetKind::Grid => Ok(false),
        };
        // a key the widget does not use may move the focus in a toolbar around it
        r.unwrap_or(false) || self.pack_key_around(ui, node, key)
    }

    /// Which widget a node of type `ty` is.
    pub(crate) fn kind(&self, ty: TypeId) -> Option<WidgetKind> {
        self.n.kind(ty).or_else(|| self.custom.kind(ty))
    }

    /// The nearest widget at or above `node`.
    pub(crate) fn widget_of(&self, ui: &Ui, node: NodeId) -> Option<(NodeId, WidgetKind)> {
        ancestors(ui, node).find_map(|n| Some((n, self.kind(crate::tree::type_of(ui, n)?)?)))
    }

    /// Queue a "change" action with the node's `on-change` name (the user
    /// changed the widget's value).
    pub fn emit_change(&mut self, ui: &Ui, node: NodeId) {
        self.emit(ui, node, atoms::ON_CHANGE, "change");
    }

    /// Queue an action for the app, named by the handler property `prop`
    /// of `node` (nothing when the property is not set).
    pub fn emit(&mut self, ui: &Ui, node: NodeId, prop: Atom, event: &'static str) {
        match action_for(ui, node, prop, event) {
            // an editor or a menu item of a property grid: the grid turns it into its own event
            Some(a) if a.name.starts_with(action::PROP) => self.gesture.inbox.push(a),
            a => self.out.extend(a),
        }
    }

    // ---- frames -----------------------------------------------------------

    /// Call once per frame after `Ui::update` (or the update in a render):
    /// builds the parts of new widgets, follows property changes (data
    /// bindings, `ui.set`), and places popups and tooltips. Returns true if
    /// something changed: draw another frame.
    ///
    /// The steps read the layout of the last update, and some of them
    /// move parts by it: a tab indicator and the tab scroll arrows, the
    /// items of a toolbar that no longer fit, a segmented control's thumb.
    /// When a step changed something, the UI is laid out again (at the
    /// size of the last update) and the steps look once more. So the next
    /// frame shows the parts where they settle, and never where the
    /// layout of the size before put them (after a resize, a frame with
    /// such parts in the wrong place looks like a ghost).
    pub fn frame(&mut self, ui: &mut Ui) -> bool {
        // widget actions of a `Ui::input` that the app did not give to
        // `handle`: the widgets take them now, so no widget is left behind
        if self.link.waiting.load(Ordering::Relaxed) {
            for a in self.link.take() {
                self.handle_inside(ui, &a);
            }
        }
        // a finger or a pen held still (it fires in `Ui::update`): the
        // menus a right click opens (a right click itself is `input`'s)
        if ui.context_menu().is_some_and(|m| m.long_press)
            && let Some(m) = ui.take_context_menu()
        {
            self.asked_menu(ui, m, &[]);
        }
        // desktop autofill: the suggestions of a field the app focused
        #[cfg(feature = "autofill")]
        self.autofill_frame(ui);
        let changed = self.frame_inside(ui);
        self.clean_out(ui); // (see `input`)
        changed
    }

    fn frame_inside(&mut self, ui: &mut Ui) -> bool {
        rf_trace::zone!("widgets.frame");
        let start = ui.context().paint_version();
        let mut changed = false;
        let (w, h) = ui.viewport();
        for pass in 0..=FRAME_PASSES {
            if pass > 0 {
                ui.update(w, h);
            }
            let (drawn, moved) = self.frame_pass(ui);
            changed |= drawn;
            // nothing moved in this pass: the layout is what the steps want
            if !moved || w <= 0.0 || h <= 0.0 {
                break;
            }
        }
        changed || ui.context().paint_version() != start
    }

    /// One look of the steps of [`Widgets::frame`] at the layout. Returns
    /// (something changed: draw, a step that places parts by the layout
    /// moved one: lay out again).
    fn frame_pass(&mut self, ui: &mut Ui) -> (bool, bool) {
        let before = ui.context().paint_version();
        let mut changed = false;
        // a new language writes numbers another way (1.5 or 1,5)
        let lang_changed = ui.language() != self.lang.as_deref();
        if lang_changed {
            self.lang = ui.language().map(str::to_string);
        }
        if self.seen == u64::MAX || lang_changed {
            self.sync_all(ui);
            // an open menu or list shows what its items have now
            self.follow_sources(ui);
        } else if before != self.seen {
            self.sync_changed(ui);
            // an open menu or list shows what its items have now
            self.follow_sources(ui);
        }
        self.place_popup(ui);
        if !self.custom.is_empty() {
            changed |= self.composites_frame(ui);
        }
        changed |= self.rulers_frame(ui);
        changed |= self.trees_frame(ui);
        changed |= self.prop_grids_frame(ui);
        // the steps that place parts by the layout (tab arrows and
        // indicators, toolbar items, segment thumbs): when they moved
        // something, the layout is out of date. (A tab list that
        // scrolled changed no property: `pack_frame` says it.)
        let v = ui.context().paint_version();
        let placed = self.pack_frame(ui);
        let mut moved = placed || ui.context().paint_version() != v;
        if !self.overlays.sources.is_empty() {
            let (c, m) = self.overlays_frame(ui);
            changed |= c;
            moved |= m;
        }
        changed |= placed;
        changed |= self.edit_ended(ui);
        changed |= self.rename_ended(ui);
        changed |= self.field_ended(ui);
        // (a push drawer that was measured: lay out again for its slide)
        let v = ui.context().paint_version();
        changed |= self.dialogs_frame(ui);
        moved |= ui.context().paint_version() != v;
        changed |= self.toasts_frame(ui);
        changed |= self.grid_frame(ui); // data-grid
        #[cfg(feature = "code-editor")]
        if !self.code_bars.is_empty() {
            changed |= self.code_bars_frame(ui);
        }
        if !self.data_grids.is_empty() {
            changed |= self.data_grids_sync(ui);
        }
        self.tooltip_frame(ui);
        self.seen = ui.context().paint_version();
        (changed || self.seen != before, moved)
    }

    /// Bring one widget's parts in line with its properties now.
    /// [`Widgets::frame`] does this for every widget after something
    /// changed. Call this right after setting a widget's properties from
    /// code (a `value`, a ruler's `start`) when the next layout should
    /// already show them: it saves a second layout.
    pub fn sync(&self, ui: &mut Ui, node: NodeId) -> Result<(), Error> {
        match crate::tree::type_of(ui, node).and_then(|ty| self.kind(ty)) {
            Some(kind) => self.sync_kind(ui, node, kind),
            None => Ok(()),
        }
    }

    pub(crate) fn sync_kind(&self, ui: &mut Ui, node: NodeId, kind: WidgetKind) -> Result<(), Error> {
        follow_required(ui, node)?;
        match kind {
            WidgetKind::Custom(i) => self.custom.sync(ui, i, node),
            kind => parts::sync(ui, &self.n, node, kind),
        }
    }

    /// When the next frame must run even without input (a tooltip waiting
    /// to show, a tree-view drag near an edge), as a time of `Ui::now`.
    pub fn wake_at(&self) -> Option<f64> {
        [self.tip.wake_at(), self.trees_wake_at(), self.dialogs_wake_at(), self.toasts_wake_at(), self.custom.wake_at(), self.pack.wake_at()].into_iter().flatten().reduce(f64::min)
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
    pub(crate) fn sync_all(&mut self, ui: &mut Ui) {
        rf_trace::zone!("widgets.sync_all");
        // from now on the frames follow the changed nodes only
        ui.context_mut().track_changes(true);
        let _ = ui.context_mut().take_changes(self.reader);
        let (data_grid_ty, carousel_ty) = (self.data_grid_ty, [self.carousel_ty, self.sortable_ty]);
        let mut known = Known::default();
        for n in ui.context().tree().iter() {
            known.add(n.id, n.ty, self.kind(n.ty), data_grid_ty, carousel_ty, self.overlays.source(n.ty).is_some());
        }
        self.known = known;
        let widgets = self.known.widgets.clone();
        let carousels = self.known.carousels.clone();
        self.sync_these(ui, &widgets, &carousels);
    }

    /// Bring the parts of the widgets in line that hold a node that
    /// changed since the last sync: a new subtree, a changed property,
    /// an option added to a select. The other widgets are not looked at.
    fn sync_changed(&mut self, ui: &mut Ui) {
        let Some(changes) = ui.context_mut().take_changes(self.reader) else {
            return self.sync_all(ui);
        };
        let ctx = ui.context();
        if changes.len() > ctx.tree().len() / 2 {
            // most of the tree is new: one walk over all of it is cheaper
            return self.sync_all(ui);
        }
        rf_trace::zone!("widgets.sync_changed");
        self.known.retain(|n| ctx.node(n).is_some());
        let (data_grid_ty, carousel_ty) = (self.data_grid_ty, [self.carousel_ty, self.sortable_ty]);
        // the changed nodes and the nodes above them: the widgets among them
        // (a node is looked at once: `seen` holds this round's number)
        self.round = self.round.wrapping_add(1);
        if self.round == 0 {
            self.seen_at.fill(0);
            self.round = 1;
        }
        let round = self.round;
        self.seen_at.resize(ctx.tree().capacity(), 0);
        let (mut widgets, mut carousels) = (Vec::new(), Vec::new());
        // nodes whose change can reach the widgets below them (an
        // inherited property like `dir`, a class, a move to another parent)
        let mut reach = Vec::new();
        for (c, bits) in changes {
            use renderfi::dirty::{ATTRS, SELECTORS, SUBTREE};
            if bits & (SUBTREE | SELECTORS | ATTRS) != 0 {
                reach.push(c);
            }
            let mut at = Some(c);
            while let Some(id) = at {
                let Some(n) = ctx.node(id) else { break };
                let i = id.index().unwrap_or(0);
                if self.seen_at[i] == round {
                    break; // (and what is above it, too)
                }
                self.seen_at[i] = round;
                let kind = self.kind(n.ty);
                let overlay = self.overlays.source(n.ty).is_some();
                self.known.add(id, n.ty, kind, data_grid_ty, carousel_ty, overlay);
                if let Some(kind) = kind {
                    widgets.push((id, kind));
                }
                if carousel_ty.contains(&Some(n.ty)) {
                    carousels.push(id);
                }
                at = n.parent;
            }
        }
        if !reach.is_empty() {
            // the widgets below those nodes
            self.round = self.round.wrapping_add(1);
            if self.round == 0 {
                self.seen_at.fill(0);
                self.round = 1;
            }
            let round = self.round;
            for r in reach {
                if let Some(i) = r.index() {
                    self.seen_at[i] = round;
                }
            }
            let below = |id: NodeId| std::iter::successors(Some(id), |&n| ctx.node(n).and_then(|n| n.parent)).any(|n| n.index().is_some_and(|i| self.seen_at[i] == round));
            widgets.extend(self.known.widgets.iter().copied().filter(|w| below(w.0)));
            carousels.extend(self.known.carousels.iter().copied().filter(|&c| below(c)));
        }
        if widgets.is_empty() && carousels.is_empty() {
            return;
        }
        // in the order of `sync_all` (by slot), each once
        widgets.sort_unstable_by_key(|w| w.0.index());
        widgets.dedup_by_key(|w| w.0);
        carousels.sort_unstable_by_key(|c| c.index());
        carousels.dedup();
        self.sync_these(ui, &widgets, &carousels);
    }

    /// Sync `widgets` and `carousels` (of `self.known`), after telling the
    /// widgets with lists of their own (tree-views, rulers, dialogs...)
    /// which of them are in the tree.
    fn sync_these(&mut self, ui: &mut Ui, widgets: &[(NodeId, WidgetKind)], carousels: &[NodeId]) {
        self.find_data_grids(ui, self.known.data_grids.clone());
        let all = &self.known.widgets;
        // a carousel's arrows and dots, and the dot of its current slide;
        // a sortable's items as drag sources
        for &node in carousels {
            let r = match crate::tree::type_of(ui, node) {
                Some(t) if Some(t) == self.sortable_ty => crate::sortable::sync(ui, node),
                _ => crate::carousel::sync(ui, node),
            };
            debug_assert!(r.is_ok(), "sync carousel or sortable: {r:?}");
        }
        self.custom.set_nodes(all);
        self.rulers = all.iter().filter(|w| w.1 == WidgetKind::Ruler).map(|w| w.0).collect();
        let trees: Vec<NodeId> = all.iter().filter(|w| w.1 == WidgetKind::Tree).map(|w| w.0).collect();
        self.pack.found(all);
        let dialogs: Vec<NodeId> = all.iter().filter(|w| matches!(w.1, WidgetKind::Dialog | WidgetKind::Drawer)).map(|w| w.0).collect();
        let grids: Vec<NodeId> = all.iter().filter(|w| w.1 == WidgetKind::Grid).map(|w| w.0).collect();
        self.find_trees(ui, &trees);
        self.find_prop_grids(ui, &grids);
        for &(node, kind) in widgets {
            // taking over a tree-view or property-grid that another
            // `Widgets` built drops its old parts, and the widgets in them
            if ui.context().node(node).is_none() {
                continue;
            }
            let r = self.sync_kind(ui, node, kind);
            debug_assert!(r.is_ok(), "sync {kind:?}: {r:?}");
        }
        self.dialogs_sync(ui, &dialogs);
    }

    // ---- popups -----------------------------------------------------------

    /// Make a new popup node in the top layer near `owner` (it closes the open one).
    /// Fill it, then call [`Widgets::show_popup`].
    pub(crate) fn new_popup(&mut self, ui: &mut Ui, owner: NodeId, class: &str, role: &str, anchor: Anchor) -> Result<NodeId, Error> {
        self.close_popup(ui);
        let node = self.add_overlay(ui, owner, "popup")?;
        ui.set(node, atoms::CLASS, class)?;
        ui.set(node, atoms::ROLE, role)?;
        // a first guess; `place_popup` fixes it once the size is known
        let (x, y) = match anchor {
            Anchor::Below(r) => (r.x, r.y + r.height),
            Anchor::Side(r) | Anchor::Submenu(r) => (r.x + r.width, r.y),
            Anchor::Point(x, y) => (x, y),
        };
        crate::tree::place_at(ui, node, x, y)?;
        // `.open` and `expanded` (`:open` in CSS, and what a screen reader
        // hears), as for a `<select>` with its list open in a browser
        ui.add_class(owner, "open")?;
        ui.set(owner, atoms::EXPANDED, "true")?;
        self.tip.hide(ui);
        Ok(node)
    }

    /// Add a node of type `ty` (a popup, a tooltip) for `owner`: in the
    /// top layer, near the owner in the tree, so it is styled as if it
    /// were in place (the rules of the owner's part of the page, its
    /// variables, its dark or light side), drawn above everything and
    /// clipped by nothing but the window. It goes into the nearest plain
    /// box at or above the owner: not into a widget that keeps its own
    /// children (a select's options, a toolbar's items), not into text.
    /// A widget of a sandboxed document whose policy keeps popups inside
    /// it gets the document's container, out of the top layer.
    pub(crate) fn add_overlay(&self, ui: &mut Ui, owner: NodeId, ty: &str) -> Result<NodeId, Error> {
        if let Some(doc) = ui.document_popup_scope(owner) {
            let node = ui.add(Some(doc), ty, "")?;
            ui.set(node, atoms::TOP_LAYER, false)?;
            return Ok(node);
        }
        // a document whose policy lets popups out: at the root (or in the
        // open modal dialog), outside the container. The popup is still the
        // document's: its actions go through the document's allowlist
        if ui.document_of(owner).is_some() {
            let root = ui.context().root().ok_or(Error::NO_NODE)?;
            let node = ui.add(Some(ui.modal_scope().unwrap_or(root)), ty, "")?;
            ui.adopt_into_document(node, owner);
            return Ok(node);
        }
        let parent = self.overlay_parent(ui, owner)?;
        ui.add(Some(parent), ty, "")
    }

    /// Where the overlay of `owner` goes in the tree (see `add_overlay`).
    pub(crate) fn overlay_parent(&self, ui: &Ui, owner: NodeId) -> Result<NodeId, Error> {
        let root = ui.context().root().ok_or(Error::NO_NODE)?;
        let plain = |n: NodeId| {
            let ctx = ui.context();
            let Some(x) = ctx.node(n) else { return false };
            let kind = self.kind(x.ty);
            // (a native widget places its children itself: a code editor, a
            // data grid; a sortable's children are its items)
            let holds_own = matches!(kind, Some(k) if !matches!(k, WidgetKind::Dialog | WidgetKind::Drawer)) || Some(x.ty) == self.data_grid_ty || Some(x.ty) == self.carousel_ty || Some(x.ty) == self.sortable_ty || ui.is_native(n);
            let part = !x.host.is_null() && x.get_set(atoms::PART).is_some();
            let shown = ui.layout(n).is_some() && ui.get(n, atoms::DISPLAY) != Ok(Value::Atom(atoms::NONE));
            n == root || (shown && !holds_own && !part && crate::tree::is_a(ui, n, "box") && !crate::tree::is_a(ui, n, "repeat") && !crate::tree::is_a(ui, n, "include"))
        };
        let mut parent = ancestors(ui, owner).find(|&n| plain(n)).unwrap_or(root);
        // (outside the open modal dialog everything is inert)
        if let Some(scope) = ui.modal_scope().filter(|&s| !inside(ui, parent, s)) {
            parent = scope;
        }
        Ok(parent)
    }

    /// Make a filled popup the open one and give it the keyboard focus.
    pub(crate) fn show_popup(&mut self, ui: &mut Ui, node: NodeId, owner: NodeId, anchor: Anchor, body: PopupBody) {
        // a context menu gives the focus back to where it was
        let back = if is(ui, owner, self.n.context_menu) { ui.focused() } else { Some(owner) };
        ui.focus(Some(node));
        self.popup = Some(Popup { node, owner, back, anchor, placed: false, body });
    }

    /// Open an empty popup for the composite widget `owner` and give it the
    /// keyboard focus. Fill the returned node with any nodes. Keys pressed
    /// in it and `widget:` actions of its nodes go to the owner's
    /// [`Composite::key`] and [`Composite::action`]. A press outside or
    /// Escape closes it; the focus then goes back to the owner. `class`
    /// and `role` are set on the popup node.
    pub fn open_popup(&mut self, ui: &mut Ui, owner: NodeId, class: &str, role: &str, anchor: Anchor) -> Result<NodeId, Error> {
        let node = self.new_popup(ui, owner, class, role, anchor)?;
        self.show_popup(ui, node, owner, anchor, PopupBody::Custom);
        Ok(node)
    }

    /// The open popup of `owner`, if it has one.
    pub fn popup_of(&self, owner: NodeId) -> Option<NodeId> {
        self.popup.as_ref().filter(|p| p.owner == owner).map(|p| p.node)
    }

    /// Close the open popup, if any.
    pub fn close_popup(&mut self, ui: &mut Ui) {
        // (the submenu nodes are inside the popup node and go with it)
        self.subs.clear();
        if let Some(p) = self.popup.take() {
            if ui.focused().is_some_and(|f| inside(ui, f, p.node)) {
                ui.focus(p.back);
            }
            let _ = ui.destroy(p.node);
            let _ = ui.remove_class(p.owner, "open");
            let _ = ui.set(p.owner, atoms::EXPANDED, "false");
        }
    }

    /// A press outside the popup, or Escape.
    fn dismiss(&mut self, ui: &mut Ui, a: &Action) {
        // a submenu: a press outside it closes it (and the ones inside it);
        // a press outside the whole menu gives the menu's own dismiss too
        if let Some(i) = self.subs.iter().position(|sub| sub.node == a.node) {
            let inside_menu = self.popup.as_ref().is_some_and(|p| inside(ui, a.target, p.node));
            if inside_menu {
                self.close_subs_from(ui, i);
            }
            return;
        }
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
        let n = self.n;
        for sub in self.subs.iter_mut().filter(|s| !s.placed) {
            if let Some(true) = place(ui, sub.node, sub.anchor) {
                sub.placed = true;
                let inner_widget = |ui: &Ui, node: NodeId| crate::tree::type_of(ui, node).is_some_and(|t| n.kind(t).is_some());
                let _ = crate::tree::adopt_parts(ui, sub.node, sub.node, &inner_widget);
            }
        }
        let Some(p) = self.popup.as_mut().filter(|p| !p.placed) else { return };
        if let Some(true) = place(ui, p.node, p.anchor) {
            p.placed = true;
            // what the popup shows are its parts: `popup::part(item)`.
            // Widgets inside (the hex field's editor) keep their own.
            let inner_widget = |ui: &Ui, node: NodeId| crate::tree::type_of(ui, node).is_some_and(|t| n.kind(t).is_some());
            let r = crate::tree::adopt_parts(ui, p.node, p.node, &inner_widget);
            debug_assert!(r.is_ok(), "popup parts: {r:?}");
        }
    }

    /// A context menu was asked for (`Ui::take_context_menu`: a right click,
    /// or a long press of a finger or a pen): the property grid's menu of
    /// the row there, and the edit menu of a text field or a code editor,
    /// unless someone answered it (`rest`: the actions of the right click).
    fn asked_menu(&mut self, ui: &mut Ui, m: renderfi::ContextMenuRequest, rest: &[Action]) {
        let r = self.prop_context_menu(ui, m.x, m.y);
        debug_assert!(r.is_ok(), "property-grid menu: {r:?}");
        // (a long press: its actions went to the app's queue, `answered` tells)
        if m.long_press && m.answered {
            return;
        }
        let r = self.edit_menu_click(ui, m.x, m.y, rest);
        debug_assert!(r.is_ok(), "edit menu: {r:?}");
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

/// A number for a new `Widgets`, to take the tree's changes with.
fn next_reader() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static READERS: AtomicU64 = AtomicU64::new(1);
    READERS.fetch_add(1, Ordering::Relaxed)
}

/// The action named by the handler property `prop` of `node`, at the
/// node's top left. None when the property is not set.
pub(crate) fn action_for(ui: &Ui, node: NodeId, prop: Atom, event: &'static str) -> Option<Action> {
    let name = match ui.context().get_set(node, prop) {
        Some(Value::String(s)) if !s.is_empty() => s.clone(),
        _ => return None,
    };
    let (x, y) = ui.layout(node).map_or((0.0, 0.0), |l| (l.rect.x, l.rect.y));
    Some(Action { name, event, node, target: node, x, y, ..Default::default() })
}

/// Make `popup` the widget's own UI, as a browser's calendar or colour
/// picker is: it shows the skin's font (class `ui-font`), not the text
/// style of the page around the widget, and it is never narrower than
/// what it holds, whatever the page's rules say about the boxes there
/// (a `.field > *` rule with a max-width also finds the popup).
pub(crate) fn own_ui(ui: &mut Ui, popup: NodeId) -> Result<(), Error> {
    ui.add_class(popup, "ui-font")?;
    ui.set_style(popup, "max-width: none; min-width: max-content")
}

/// Move `node` next to `anchor`, inside the root. Returns None while the
/// node has no layout yet, Some(true) when placed.
pub(crate) fn place(ui: &mut Ui, node: NodeId, anchor: Anchor) -> Option<bool> {
    let (_, view) = root_rect(ui)?;
    let size = ui.layout(node)?.rect;
    let (w, h) = (size.width, size.height);
    // right to left: a popup lines up with the right edge of its anchor
    // and opens towards the left
    let rtl = crate::tree::is_rtl(ui, node);
    let (x, y) = match anchor {
        Anchor::Below(r) => {
            let below = r.y + r.height;
            let y = if below + h > view.y + view.height && r.y - h >= view.y { r.y - h } else { below };
            (if rtl { r.x + r.width - w } else { r.x }, y)
        }
        Anchor::Side(r) => {
            let gap = crate::tree::var_number(ui, node, "--rf-popup-gap", SIDE_GAP as f64) as f32;
            let (right, left) = (r.x + r.width + gap, r.x - gap - w);
            let fits_right = right + w <= view.x + view.width;
            let x = if rtl { if left >= view.x || !fits_right { left } else { right } } else if !fits_right && left >= view.x { left } else { right };
            (x, r.y + (r.height - h) / 2.0)
        }
        Anchor::Submenu(r) => {
            let gap = crate::tree::var_number(ui, node, "--rf-popup-gap", 0.0) as f32;
            let (right, left) = (r.x + r.width + gap, r.x - gap - w);
            let fits_right = right + w <= view.x + view.width;
            let x = if rtl { if left >= view.x || !fits_right { left } else { right } } else if !fits_right && left >= view.x { left } else { right };
            (x, r.y)
        }
        Anchor::Point(x, y) => {
            let x = if rtl { if x - w >= view.x { x - w } else { x } } else if x + w > view.x + view.width { x - w } else { x };
            let y = if y + h > view.y + view.height { y - h } else { y };
            (x, y)
        }
    };
    let x = x.min(view.x + view.width - w).max(view.x);
    let y = y.min(view.y + view.height - h).max(view.y);
    crate::tree::place_at(ui, node, x, y).ok()?;
    Some(true)
}

/// How many times [`Widgets::frame`] lays the UI out again in one frame
/// when its steps moved parts. One is mostly enough (tab scroll arrows
/// show, then the active tab scrolls into the narrower list).
const FRAME_PASSES: usize = 3;

/// Space between a rect and a popup placed at its side. A skin changes
/// it with the variable `--rf-popup-gap`.
const SIDE_GAP: f32 = 6.0;

/// `v` snapped to `min + n * step` (no snapping when step is 0) and kept
/// inside `[min, max]`. Tiny float errors are rounded away.
pub fn snap(v: f64, min: f64, max: f64, step: f64) -> f64 {
    let v = if step > 0.0 { min + ((v - min) / step).round() * step } else { v };
    let v = v.clamp(min.min(max), max);
    // 0.1 + 0.2 -> 0.3, not 0.30000000000000004
    let r = (v * 1e9).round() / 1e9;
    if r.is_finite() { r } else { v }
}
