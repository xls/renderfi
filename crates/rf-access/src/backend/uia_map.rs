//! What UI Automation says for a node, without OS code, so it is tested
//! on every OS: the control type, the patterns a node has, the property
//! values, the request each pattern method makes, the events for the
//! changes between two snapshots, and the text range moves of the Text
//! pattern. `uia` only turns these into COM calls.
//!
//! The numbers are the ones of `UIAutomationClient.h` / `UIAutomationCore.h`.

use crate::text::{self, Unit};
use crate::{AccessId, Change, Item, Live, RelationKind, Request, Snapshot};
use renderfi::Rect;
use std::borrow::Cow;

// Properties (UIA_*PropertyId).
pub const P_CONTROL_TYPE: i32 = 30003;
pub const P_LOCALIZED_CONTROL_TYPE: i32 = 30004;
pub const P_NAME: i32 = 30005;
pub const P_HAS_KEYBOARD_FOCUS: i32 = 30008;
pub const P_IS_KEYBOARD_FOCUSABLE: i32 = 30009;
pub const P_IS_ENABLED: i32 = 30010;
pub const P_AUTOMATION_ID: i32 = 30011;
pub const P_HELP_TEXT: i32 = 30013;
pub const P_IS_CONTROL_ELEMENT: i32 = 30016;
pub const P_IS_CONTENT_ELEMENT: i32 = 30017;
pub const P_LABELED_BY: i32 = 30018;
pub const P_IS_PASSWORD: i32 = 30019;
pub const P_IS_OFFSCREEN: i32 = 30022;
pub const P_ORIENTATION: i32 = 30023;
pub const P_FRAMEWORK_ID: i32 = 30024;
pub const P_VALUE_VALUE: i32 = 30045;
pub const P_VALUE_IS_READ_ONLY: i32 = 30046;
pub const P_RANGE_VALUE: i32 = 30047;
pub const P_RANGE_IS_READ_ONLY: i32 = 30048;
pub const P_RANGE_MINIMUM: i32 = 30049;
pub const P_RANGE_MAXIMUM: i32 = 30050;
pub const P_RANGE_LARGE_CHANGE: i32 = 30051;
pub const P_RANGE_SMALL_CHANGE: i32 = 30052;
pub const P_EXPAND_COLLAPSE_STATE: i32 = 30070;
pub const P_IS_SELECTED: i32 = 30079;
pub const P_TOGGLE_STATE: i32 = 30086;
pub const P_CONTROLLER_FOR: i32 = 30104;
pub const P_DESCRIBED_BY: i32 = 30105;
pub const P_LIVE_SETTING: i32 = 30135;
pub const P_POSITION_IN_SET: i32 = 30152;
pub const P_SIZE_OF_SET: i32 = 30153;
pub const P_LEVEL: i32 = 30154;
pub const P_FULL_DESCRIPTION: i32 = 30159;

// Events (UIA_*EventId).
// (these two are raised by the backend itself)
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub const E_FOCUS_CHANGED: i32 = 20005;
pub const E_ELEMENT_SELECTED: i32 = 20012;
pub const E_TEXT_SELECTION_CHANGED: i32 = 20014;
pub const E_TEXT_CHANGED: i32 = 20015;
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub const E_LIVE_REGION_CHANGED: i32 = 20024;

// Control types (UIA_*ControlTypeId).
const BUTTON: i32 = 50000;
const CHECK_BOX: i32 = 50002;
const COMBO_BOX: i32 = 50003;
const EDIT: i32 = 50004;
const HYPERLINK: i32 = 50005;
const IMAGE: i32 = 50006;
const LIST_ITEM: i32 = 50007;
const LIST: i32 = 50008;
const MENU: i32 = 50009;
const MENU_BAR: i32 = 50010;
const MENU_ITEM: i32 = 50011;
const PROGRESS_BAR: i32 = 50012;
const RADIO_BUTTON: i32 = 50013;
const SCROLL_BAR: i32 = 50014;
const SLIDER: i32 = 50015;
const SPINNER: i32 = 50016;
const STATUS_BAR: i32 = 50017;
const TAB: i32 = 50018;
const TAB_ITEM: i32 = 50019;
const TEXT: i32 = 50020;
const TOOL_BAR: i32 = 50021;
const TOOL_TIP: i32 = 50022;
const TREE: i32 = 50023;
const TREE_ITEM: i32 = 50024;
const CUSTOM: i32 = 50025;
const GROUP: i32 = 50026;
const DATA_GRID: i32 = 50028;
const DATA_ITEM: i32 = 50029;
const DOCUMENT: i32 = 50030;
const PANE: i32 = 50033;
const HEADER_ITEM: i32 = 50035;
const TABLE: i32 = 50036;
const SEPARATOR: i32 = 50038;

// ToggleState, ExpandCollapseState, LiveSetting, OrientationType.
pub const TOGGLE_OFF: i32 = 0;
pub const TOGGLE_ON: i32 = 1;
pub const COLLAPSED: i32 = 0;
pub const EXPANDED: i32 = 1;
const LIVE_OFF: i32 = 0;
const LIVE_POLITE: i32 = 1;
const LIVE_ASSERTIVE: i32 = 2;
const ORIENTATION_HORIZONTAL: i32 = 1;
const ORIENTATION_VERTICAL: i32 = 2;

// TextUnit.
pub const UNIT_CHARACTER: i32 = 0;
pub const UNIT_FORMAT: i32 = 1;
pub const UNIT_WORD: i32 = 2;
pub const UNIT_LINE: i32 = 3;
pub const UNIT_PARAGRAPH: i32 = 4;

/// `UiaAppendRuntimeId`: UIA puts the window's part of the id in front.
const APPEND_RUNTIME_ID: i32 = 3;

/// The control patterns this backend gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pattern {
    Invoke,
    Selection,
    Value,
    RangeValue,
    ExpandCollapse,
    Grid,
    GridItem,
    SelectionItem,
    Table,
    TableItem,
    Text,
    Toggle,
    ScrollItem,
}

impl Pattern {
    const ALL: [Pattern; 13] = [
        Pattern::Invoke,
        Pattern::Selection,
        Pattern::Value,
        Pattern::RangeValue,
        Pattern::ExpandCollapse,
        Pattern::Grid,
        Pattern::GridItem,
        Pattern::SelectionItem,
        Pattern::Table,
        Pattern::TableItem,
        Pattern::Text,
        Pattern::Toggle,
        Pattern::ScrollItem,
    ];

    /// The UIA pattern id (`UIA_*PatternId`).
    pub fn id(self) -> i32 {
        match self {
            Pattern::Invoke => 10000,
            Pattern::Selection => 10001,
            Pattern::Value => 10002,
            Pattern::RangeValue => 10003,
            Pattern::ExpandCollapse => 10005,
            Pattern::Grid => 10006,
            Pattern::GridItem => 10007,
            Pattern::SelectionItem => 10010,
            Pattern::Table => 10012,
            Pattern::TableItem => 10013,
            Pattern::Text => 10014,
            Pattern::Toggle => 10015,
            Pattern::ScrollItem => 10017,
        }
    }

    pub fn from_id(id: i32) -> Option<Pattern> {
        Pattern::ALL.into_iter().find(|p| p.id() == id)
    }
}

/// A property value, before it becomes a `VARIANT`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Val<'a> {
    /// Not set: UIA uses its default.
    Empty,
    Bool(bool),
    I32(i32),
    F64(f64),
    Str(Cow<'a, str>),
    /// One element of the same window.
    Element(AccessId),
    /// Elements of the same window.
    Elements(Vec<AccessId>),
}

impl Val<'_> {
    pub fn into_owned(self) -> Val<'static> {
        match self {
            Val::Str(s) => Val::Str(Cow::Owned(s.into_owned())),
            Val::Empty => Val::Empty,
            Val::Bool(b) => Val::Bool(b),
            Val::I32(i) => Val::I32(i),
            Val::F64(f) => Val::F64(f),
            Val::Element(e) => Val::Element(e),
            Val::Elements(e) => Val::Elements(e),
        }
    }
}

fn str(s: &str) -> Val<'_> {
    Val::Str(Cow::Borrowed(s))
}

/// The UIA control type of a node and its English name (UIA says the
/// name of the standard types itself; we give it for all).
pub(crate) fn control_type(item: &Item) -> (i32, &str) {
    let r = item.role.as_str();
    match r {
        "button" => (BUTTON, "button"),
        "switch" => (BUTTON, "toggle switch"),
        "text" => (TEXT, "text"),
        "heading" => (TEXT, "heading"),
        "alert" => (TEXT, "alert"),
        "math" => (TEXT, "math"),
        "textbox" | "searchbox" => (EDIT, "edit"),
        "terminal" => (DOCUMENT, "terminal"),
        "checkbox" => (CHECK_BOX, "check box"),
        "radio" => (RADIO_BUTTON, "radio button"),
        "slider" => (SLIDER, "slider"),
        "scrollbar" => (SCROLL_BAR, "scroll bar"),
        "spinbutton" => (SPINNER, "spinner"),
        "combobox" => (COMBO_BOX, "combo box"),
        "listbox" | "list" => (LIST, "list"),
        "option" | "listitem" => (LIST_ITEM, "list item"),
        "tablist" => (TAB, "tab"),
        "tab" => (TAB_ITEM, "tab item"),
        "tabpanel" => (PANE, "tab panel"),
        "dialog" | "alertdialog" => (PANE, "dialog"),
        "table" => (TABLE, "table"),
        "grid" | "treegrid" => (DATA_GRID, "data grid"),
        "tree" if item.is_table() => (DATA_GRID, "tree grid"),
        "tree" => (TREE, "tree"),
        "treeitem" => (TREE_ITEM, "tree item"),
        "row" => (DATA_ITEM, "row"),
        "cell" | "gridcell" => (DATA_ITEM, "cell"),
        "columnheader" => (HEADER_ITEM, "column header"),
        "rowheader" => (HEADER_ITEM, "row header"),
        "progressbar" => (PROGRESS_BAR, "progress bar"),
        "separator" | "splitter" => (SEPARATOR, "separator"),
        "menubar" => (MENU_BAR, "menu bar"),
        "menu" => (MENU, "menu"),
        "menuitem" => (MENU_ITEM, "menu item"),
        "tooltip" => (TOOL_TIP, "tool tip"),
        "image" => (IMAGE, "image"),
        "toolbar" => (TOOL_BAR, "tool bar"),
        "statusbar" | "status" => (STATUS_BAR, "status bar"),
        "link" => (HYPERLINK, "link"),
        "" | "group" | "radiogroup" | "none" | "generic" => (GROUP, "group"),
        _ => (CUSTOM, r),
    }
}

/// A container with no name and no meaning of its own: left out of the
/// control view (its children still show).
fn is_plain(item: &Item) -> bool {
    item.name.is_empty() && matches!(item.role.as_str(), "" | "group" | "none" | "generic")
}

/// A node whose checked state is a toggle (a radio button is a
/// selection item instead).
fn toggles(item: &Item) -> bool {
    matches!(item.role.as_str(), "checkbox" | "switch") || (item.checked.is_some() && item.role != "radio")
}

/// A node that can be selected in its container.
fn selectable(item: &Item) -> bool {
    matches!(item.role.as_str(), "option" | "listitem" | "tab" | "treeitem" | "radio" | "row" | "cell" | "gridcell")
}

/// The action of a native widget's part that Invoke, Toggle or
/// SelectionItem runs: its first action that is not a step or an
/// open/close (those have their own patterns).
fn part_action(item: &Item) -> Option<&'static str> {
    item.actions.iter().copied().find(|a| !matches!(*a, "increment" | "decrement" | "expand" | "collapse"))
}

/// A click, or the part's own action.
fn press(item: &Item) -> Option<Request> {
    if item.id.part != 0 {
        return part_action(item).map(|a| Request::Part(item.id, a));
    }
    item.actions.contains(&"click").then_some(Request::Click(item.id))
}

/// Does `item` have pattern `p`?
pub(crate) fn supports(snap: &Snapshot, item: &Item, p: Pattern) -> bool {
    match p {
        Pattern::Invoke => press(item).is_some() && !toggles(item) && !selectable(item),
        Pattern::Toggle => toggles(item),
        Pattern::Value => value_text(item).is_some(),
        Pattern::RangeValue => item.range.is_some(),
        Pattern::ExpandCollapse => item.expanded.is_some(),
        Pattern::SelectionItem => selectable(item),
        Pattern::Selection => item.selects_children(),
        Pattern::ScrollItem => item.parent.is_some(),
        Pattern::Text => item.text().is_some(),
        Pattern::Grid | Pattern::Table => item.is_table(),
        Pattern::GridItem | Pattern::TableItem => item.is_cell() && snap.table_of(item.id).is_some(),
    }
}

/// The text of the Value pattern: a field's text, or the value text of a
/// node that has one and no number (a combo box's choice).
pub(crate) fn value_text(item: &Item) -> Option<&str> {
    if item.is_text_field() {
        return Some(item.value.as_deref().unwrap_or(""));
    }
    item.value.as_deref().filter(|_| item.range.is_none() && item.text().is_none())
}

/// Can the Value pattern set the text?
fn value_writable(item: &Item) -> bool {
    item.writable()
}

pub(crate) fn toggle_state(item: &Item) -> i32 {
    if item.checked == Some(true) { TOGGLE_ON } else { TOGGLE_OFF }
}

pub(crate) fn expand_state(item: &Item) -> i32 {
    if item.expanded == Some(true) { EXPANDED } else { COLLAPSED }
}

/// The RangeValue `SmallChange`: the step, else a hundredth of the range.
pub(crate) fn small_change(item: &Item) -> f64 {
    let Some(r) = item.range else { return 0.0 };
    let span = r.max - r.min;
    if r.step > 0.0 {
        r.step
    } else if span.is_finite() && span > 0.0 && span < 1e300 {
        span / 100.0
    } else {
        1.0
    }
}

/// The RangeValue `LargeChange`: ten small changes, at most the range.
pub(crate) fn large_change(item: &Item) -> f64 {
    let Some(r) = item.range else { return 0.0 };
    let big = small_change(item) * 10.0;
    let span = r.max - r.min;
    if span.is_finite() && span > 0.0 { big.min(span) } else { big }
}

/// The 1-based place of a list item, tab, tree item or radio button
/// among its siblings of the same role, and their number.
pub(crate) fn set_position(snap: &Snapshot, item: &Item) -> Option<(i32, i32)> {
    // (a row of a virtual list says its place in the whole list)
    if item.pos_in_set > 0 && item.set_size > 0 {
        return Some((item.pos_in_set as i32, item.set_size as i32));
    }
    if !matches!(item.role.as_str(), "option" | "listitem" | "treeitem" | "tab" | "radio" | "menuitem") {
        return None;
    }
    let parent = snap.get(item.parent?)?;
    let mut at = None;
    let mut n = 0;
    for &c in &parent.children {
        if snap.get(c).is_some_and(|s| s.role == item.role) {
            n += 1;
            if c == item.id {
                at = Some(n);
            }
        }
    }
    at.map(|a| (a, n))
}

/// The `AutomationId` of a node: stable while the node lives.
pub(crate) fn automation_id(id: AccessId) -> String {
    match id.part {
        0 => format!("n{:x}", id.node.0),
        p => format!("n{:x}p{p:x}", id.node.0),
    }
}

/// The runtime id of a node: UIA adds the window in front.
pub(crate) fn runtime_id(id: AccessId) -> [i32; 5] {
    let (n, p) = (id.node.0, id.part);
    [APPEND_RUNTIME_ID, n as u32 as i32, (n >> 32) as u32 as i32, p as u32 as i32, (p >> 32) as u32 as i32]
}

/// The nearest container above `item` whose children are selected.
pub(crate) fn selection_container(snap: &Snapshot, item: &Item) -> Option<AccessId> {
    snap.ancestor(item.id, Item::selects_children).map(|c| c.id)
}

/// The value of property `prop` for `item`. Properties of patterns the
/// node does not have are `Empty`.
pub(crate) fn property<'a>(snap: &'a Snapshot, item: &'a Item, prop: i32) -> Val<'a> {
    let pattern = |p| supports(snap, item, p);
    let related = |kind: RelationKind| snap.relations(item.id).into_iter().find(|(k, _)| *k == kind).map(|(_, v)| v);
    match prop {
        P_CONTROL_TYPE => Val::I32(control_type(item).0),
        P_LOCALIZED_CONTROL_TYPE => str(control_type(item).1),
        P_NAME => str(&item.name),
        P_HELP_TEXT | P_FULL_DESCRIPTION if !item.description.is_empty() => str(&item.description),
        P_AUTOMATION_ID => Val::Str(Cow::Owned(automation_id(item.id))),
        P_FRAMEWORK_ID => str("renderfi"),
        P_HAS_KEYBOARD_FOCUS => Val::Bool(snap.focus == Some(item.id)),
        P_IS_KEYBOARD_FOCUSABLE => Val::Bool(item.focusable() && !item.disabled),
        P_IS_ENABLED => Val::Bool(!item.disabled),
        P_IS_OFFSCREEN => Val::Bool(item.bounds.width <= 0.0 || item.bounds.height <= 0.0),
        P_IS_CONTROL_ELEMENT | P_IS_CONTENT_ELEMENT => Val::Bool(!is_plain(item)),
        P_ORIENTATION if matches!(item.role.as_str(), "slider" | "scrollbar" | "separator" | "splitter" | "toolbar" | "tablist" | "menubar") => {
            Val::I32(if item.vertical { ORIENTATION_VERTICAL } else { ORIENTATION_HORIZONTAL })
        }
        P_LIVE_SETTING => Val::I32(match item.live() {
            Some(Live::Polite) => LIVE_POLITE,
            Some(Live::Assertive) => LIVE_ASSERTIVE,
            None => LIVE_OFF,
        }),
        P_LEVEL if item.level > 0 => Val::I32(item.level as i32),
        P_POSITION_IN_SET | P_SIZE_OF_SET => match set_position(snap, item) {
            Some((at, n)) => Val::I32(if prop == P_POSITION_IN_SET { at } else { n }),
            None => Val::Empty,
        },
        // a password field: its Value is mask dots, and password
        // managers look for it
        P_IS_PASSWORD => Val::Bool(item.protected),
        P_LABELED_BY => related(RelationKind::LabelledBy).and_then(|v| v.first().copied()).map_or(Val::Empty, Val::Element),
        P_DESCRIBED_BY => related(RelationKind::DescribedBy).map_or(Val::Empty, Val::Elements),
        P_CONTROLLER_FOR => related(RelationKind::ControllerFor).map_or(Val::Empty, Val::Elements),
        P_VALUE_VALUE if pattern(Pattern::Value) => value_text(item).map_or(Val::Empty, str),
        P_VALUE_IS_READ_ONLY if pattern(Pattern::Value) => Val::Bool(!value_writable(item)),
        P_RANGE_VALUE | P_RANGE_MINIMUM | P_RANGE_MAXIMUM | P_RANGE_SMALL_CHANGE | P_RANGE_LARGE_CHANGE => match item.range {
            Some(r) => Val::F64(match prop {
                P_RANGE_VALUE => r.value,
                P_RANGE_MINIMUM => r.min,
                P_RANGE_MAXIMUM => r.max,
                P_RANGE_SMALL_CHANGE => small_change(item),
                _ => large_change(item),
            }),
            None => Val::Empty,
        },
        P_RANGE_IS_READ_ONLY if item.range.is_some() => Val::Bool(item.disabled),
        P_EXPAND_COLLAPSE_STATE if pattern(Pattern::ExpandCollapse) => Val::I32(expand_state(item)),
        P_IS_SELECTED if pattern(Pattern::SelectionItem) => Val::Bool(item.selected),
        P_TOGGLE_STATE if pattern(Pattern::Toggle) => Val::I32(toggle_state(item)),
        _ => Val::Empty,
    }
}

// The requests of the pattern methods. None: the method fails
// (`UIA_E_INVALIDOPERATION` or `UIA_E_ELEMENTNOTENABLED`).

/// `IInvokeProvider::Invoke`.
pub(crate) fn invoke(item: &Item) -> Option<Request> {
    press(item).filter(|_| !item.disabled)
}

/// `IToggleProvider::Toggle`: a click (or the part's action).
pub(crate) fn toggle(item: &Item) -> Option<Request> {
    if item.disabled {
        return None;
    }
    press(item).or_else(|| (item.id.part == 0).then_some(Request::Click(item.id)))
}

/// `IValueProvider::SetValue`: a field's new text, or a number for a
/// node with a range.
pub(crate) fn set_value(item: &Item, text: &str) -> Option<Request> {
    if value_writable(item) {
        return Some(Request::SetText(item.id, text.to_string()));
    }
    let v = text.trim().parse::<f64>().ok()?;
    set_range_value(item, v)
}

/// `IRangeValueProvider::SetValue`: clamped to the range (a scroll bar or
/// a native widget's part takes the value itself, see `crate::apply`).
pub(crate) fn set_range_value(item: &Item, v: f64) -> Option<Request> {
    let r = item.range.filter(|_| !item.disabled && v.is_finite())?;
    // (max then min, not clamp: an app's range can have min above max)
    Some(Request::SetValue(item.id, v.max(r.min).min(r.max)))
}

/// `IExpandCollapseProvider::Expand` (true) and `Collapse` (false).
pub(crate) fn expand(item: &Item, open: bool) -> Option<Request> {
    item.expanded.filter(|_| !item.disabled).map(|_| Request::Expand(item.id, open))
}

/// `ISelectionItemProvider::Select` and `AddToSelection`: a click, or a
/// part's "select" action.
pub(crate) fn select(item: &Item) -> Option<Request> {
    if item.disabled {
        return None;
    }
    if item.id.part != 0 {
        let a = item.actions.iter().copied().find(|a| *a == "select").or_else(|| part_action(item))?;
        return Some(Request::Part(item.id, a));
    }
    Some(Request::Click(item.id))
}

/// `ITextRangeProvider::Select`: only a field that can be edited selects.
pub(crate) fn select_text(item: &Item, a: usize, b: usize) -> Option<Request> {
    (item.is_text_field() && !item.disabled).then_some(Request::Select(item.id, a, b))
}

// Text ranges: character offsets in `item.text()`.

/// The (start, end) in characters of `unit` (a `TextUnit`) around `at`.
/// Format counts as Word, Paragraph is a line of the text (up to `\n`),
/// Page and Document are the whole text.
pub(crate) fn unit_range(s: &str, lines: Option<&[(usize, usize)]>, at: usize, unit: i32) -> (usize, usize) {
    match unit {
        UNIT_CHARACTER => text::range_at(s, at, Unit::Char),
        UNIT_FORMAT | UNIT_WORD => text::range_at(s, at, Unit::Word),
        UNIT_LINE => text::range_in(s, at, Unit::Line, lines),
        UNIT_PARAGRAPH => text::range_at(s, at, Unit::Line),
        _ => (0, text::char_count(s)),
    }
}

/// Moves `pos` over `count` unit boundaries (back when negative). Returns
/// the new place and how many boundaries it crossed.
pub(crate) fn move_position(s: &str, lines: Option<&[(usize, usize)]>, pos: usize, unit: i32, count: i32) -> (usize, i32) {
    let n = text::char_count(s);
    let mut pos = pos.min(n);
    let mut moved = 0;
    if count > 0 {
        while moved < count && pos < n {
            let (_, end) = unit_range(s, lines, pos, unit);
            pos = if end > pos { end } else { n };
            moved += 1;
        }
    } else {
        while moved > count && pos > 0 {
            pos = unit_range(s, lines, pos - 1, unit).0;
            moved -= 1;
        }
    }
    (pos, moved)
}

/// `ITextRangeProvider::ExpandToEnclosingUnit`.
pub(crate) fn expand_range(s: &str, lines: Option<&[(usize, usize)]>, (a, _): (usize, usize), unit: i32) -> (usize, usize) {
    unit_range(s, lines, a, unit)
}

/// `ITextRangeProvider::Move`: the range moves `count` units; a range
/// that was not empty then covers one unit, an empty one stays empty.
pub(crate) fn move_range(s: &str, lines: Option<&[(usize, usize)]>, (a, b): (usize, usize), unit: i32, count: i32) -> ((usize, usize), i32) {
    if count == 0 {
        return ((a, b), 0);
    }
    let empty = a == b;
    let start = if empty { a } else { unit_range(s, lines, a, unit).0 };
    let (start, moved) = move_position(s, lines, start, unit, count);
    if moved == 0 {
        return ((a, b), 0);
    }
    let end = if empty { start } else { move_position(s, lines, start, unit, 1).0 };
    ((start, end), moved)
}

/// `ITextRangeProvider::MoveEndpointByUnit`: moves the start (`start`
/// true) or the end; the other end follows when they would cross.
pub(crate) fn move_endpoint(s: &str, lines: Option<&[(usize, usize)]>, (a, b): (usize, usize), start: bool, unit: i32, count: i32) -> ((usize, usize), i32) {
    let (p, moved) = move_position(s, lines, if start { a } else { b }, unit, count);
    let r = if start { (p, b.max(p)) } else { (a.min(p), p) };
    (r, moved)
}

/// `ITextRangeProvider::FindText` inside `(a, b)`: the first (or last)
/// place of `needle`.
pub(crate) fn find_text(s: &str, (a, b): (usize, usize), needle: &str, backward: bool, ignore_case: bool) -> Option<(usize, usize)> {
    let hay: Vec<char> = text::slice(s, a, b).chars().collect();
    let pin: Vec<char> = needle.chars().collect();
    if pin.is_empty() || pin.len() > hay.len() {
        return None;
    }
    let same = |x: char, y: char| x == y || (ignore_case && x.to_lowercase().eq(y.to_lowercase()));
    let hit = |i: usize| hay[i..i + pin.len()].iter().zip(&pin).all(|(&x, &y)| same(x, y));
    let mut starts = 0..=hay.len() - pin.len();
    let at = if backward { starts.rfind(|&i| hit(i)) } else { starts.find(|&i| hit(i)) }?;
    Some((a + at, a + at + pin.len()))
}

/// The caret or selection of `item` as a text range: the field being
/// edited, or a terminal's caret. None: no caret in this node.
pub(crate) fn text_selection(snap: &Snapshot, item: &Item) -> Option<(usize, usize)> {
    let sel = snap.caret.filter(|c| c.node == item.id).map(|c| c.selection).or_else(|| item.caret.map(|o| (o, o)))?;
    Some((sel.0.min(sel.1), sel.0.max(sel.1)))
}

/// The rectangles (window coordinates, logical) of characters `a..b`:
/// one per drawn line. Without a layout, the node's bounds. An empty
/// range at a known place is a rectangle of no width (the caret).
pub(crate) fn range_rects(item: &Item, a: usize, b: usize) -> Vec<Rect> {
    let s = item.text().unwrap_or("");
    let Some(g) = item.geometry.as_ref() else {
        return if a < b { vec![item.bounds] } else { Vec::new() };
    };
    let n = text::char_count(s);
    if a == b {
        let mut r = g.char_rect(s, a.min(n.saturating_sub(1)));
        if a >= n && n > 0 {
            r.x += r.width;
        }
        r.width = 0.0;
        return vec![r];
    }
    g.lines(s)
        .into_iter()
        .filter_map(|(l0, l1)| {
            let (x0, x1) = (a.max(l0), b.min(l1));
            (x0 < x1).then(|| g.range_rect(s, x0, x1))
        })
        .collect()
}

/// A window rectangle (logical px) in screen pixels: `scale` device
/// pixels per logical pixel, `origin` the client area's corner on the
/// screen.
pub(crate) fn to_screen(r: Rect, scale: f64, origin: (i32, i32)) -> [f64; 4] {
    let s = scale;
    [r.x as f64 * s + origin.0 as f64, r.y as f64 * s + origin.1 as f64, r.width as f64 * s, r.height as f64 * s]
}

/// A point in screen pixels to window coordinates (logical px).
pub(crate) fn to_window(x: f64, y: f64, scale: f64, origin: (i32, i32)) -> (f32, f32) {
    let s = if scale > 0.0 { scale } else { 1.0 };
    (((x - origin.0 as f64) / s) as f32, ((y - origin.1 as f64) / s) as f32)
}

/// One UIA event to raise.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum UiaEvent {
    /// `UIA_AutomationFocusChangedEventId` on the node.
    Focus(AccessId),
    /// `UiaRaiseAutomationPropertyChangedEvent`.
    Property { id: AccessId, prop: i32, old: Val<'static>, new: Val<'static> },
    /// `StructureChangeType_ChildAdded`, raised on the new child.
    ChildAdded(AccessId),
    /// `StructureChangeType_ChildRemoved`, raised on the parent (None: the
    /// window's root) with the runtime id of the child.
    ChildRemoved { parent: Option<AccessId>, child: AccessId },
    /// `StructureChangeType_ChildrenInvalidated` on the parent.
    ChildrenInvalidated(Option<AccessId>),
    /// Another event id (`E_*`) on the node.
    Event(AccessId, i32),
    /// `UiaRaiseNotificationEvent` (else a live region event).
    Notify { id: AccessId, text: String, assertive: bool },
}

/// More children than this changed at once: one "invalidated" event.
const MANY_CHILDREN: usize = 4;

/// The UIA events for `changes` (from `old` to `new`).
pub(crate) fn events(old: &Snapshot, new: &Snapshot, changes: &[Change]) -> Vec<UiaEvent> {
    let mut out = Vec::new();
    let mut prop = |id: AccessId, prop: i32| {
        let (Some(o), Some(n)) = (old.get(id), new.get(id)) else { return };
        let (a, b) = (property(old, o, prop), property(new, n, prop));
        if a != b {
            out.push(UiaEvent::Property { id, prop, old: a.into_owned(), new: b.into_owned() });
        }
    };
    let mut rest = Vec::new();
    for c in changes {
        match c {
            Change::Name(id) => prop(*id, P_NAME),
            Change::Description(id) => prop(*id, P_HELP_TEXT),
            Change::Role(id) => {
                prop(*id, P_IS_PASSWORD);
                prop(*id, P_CONTROL_TYPE);
                prop(*id, P_LOCALIZED_CONTROL_TYPE);
            }
            Change::Value(id) => {
                prop(*id, P_VALUE_VALUE);
                prop(*id, P_RANGE_VALUE);
                if new.get(*id).is_some_and(|i| i.text_in_value()) {
                    rest.push(UiaEvent::Event(*id, E_TEXT_CHANGED));
                }
            }
            Change::States(id) => {
                for p in [P_TOGGLE_STATE, P_EXPAND_COLLAPSE_STATE, P_IS_SELECTED, P_IS_ENABLED, P_IS_OFFSCREEN, P_VALUE_IS_READ_ONLY] {
                    prop(*id, p);
                }
            }
            other => other_events(&mut rest, old, new, other),
        }
    }
    out.extend(rest);
    out
}

/// The events of the changes that are not property changes.
fn other_events(out: &mut Vec<UiaEvent>, old: &Snapshot, new: &Snapshot, c: &Change) {
    match c {
        Change::Children { parent, removed, added } => {
            if removed.len() + added.len() > MANY_CHILDREN {
                out.push(UiaEvent::ChildrenInvalidated(*parent));
            } else {
                out.extend(removed.iter().map(|&(_, child)| UiaEvent::ChildRemoved { parent: *parent, child }));
                out.extend(added.iter().map(|&(_, child)| UiaEvent::ChildAdded(child)));
            }
        }
        Change::Selection(container) => {
            let before = old.selected_under(*container);
            for id in new.selected_under(*container).into_iter().filter(|id| !before.contains(id)) {
                out.push(UiaEvent::Event(id, E_ELEMENT_SELECTED));
            }
        }
        Change::Focus { new: Some(id), .. } => out.push(UiaEvent::Focus(*id)),
        // a caret move is a selection change in UIA; one event for both
        Change::Caret(id) | Change::TextSelection(id) => {
            let e = UiaEvent::Event(*id, E_TEXT_SELECTION_CHANGED);
            if !out.contains(&e) {
                out.push(e);
            }
        }
        Change::Announce { id, text, live } => out.push(UiaEvent::Notify { id: *id, text: text.clone(), assertive: *live == Live::Assertive }),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Caret, Range};
    use renderfi::{NodeId, Relation, TableInfo};

    fn id(n: u64) -> AccessId {
        AccessId::node(NodeId(n))
    }

    fn item(n: u64, parent: Option<u64>, children: &[u64], role: &str) -> Item {
        Item {
            id: id(n),
            parent: parent.map(id),
            children: children.iter().map(|&c| id(c)).collect(),
            role: role.into(),
            name: String::new(),
            description: String::new(),
            value: None,
            range: None,
            vertical: false,
            bounds: Rect::new(0.0, 0.0, 10.0, 10.0),
            focused: false,
            disabled: false,
            checked: None,
            expanded: None,
            selected: false,
            multiline: false,
            protected: false,
            readonly: false,
            level: 0,
            set_size: 0,
            pos_in_set: 0,
            actions: Vec::new(),
            relations: Vec::new(),
            caret: None,
            table: TableInfo::default(),
            geometry: None,
        }
    }

    fn snap(items: Vec<Item>) -> Snapshot {
        Snapshot::from_items(items, None, None)
    }

    /// A window with a list of two options, a check box, a slider, a field
    /// and a button labelled by a text.
    fn form() -> Snapshot {
        let mut list = item(2, Some(1), &[3, 4], "listbox");
        list.name = "Fruit".into();
        let mut a = item(3, Some(2), &[], "option");
        a.actions = vec!["click"];
        a.selected = true;
        let mut b = item(4, Some(2), &[], "option");
        b.actions = vec!["click"];
        let mut check = item(5, Some(1), &[], "checkbox");
        check.actions = vec!["click"];
        check.checked = Some(true);
        let mut slider = item(6, Some(1), &[], "slider");
        slider.range = Some(Range { value: 0.5, min: 0.0, max: 1.0, step: 0.0 });
        slider.value = Some("0.5".into());
        let mut field = item(7, Some(1), &[], "textbox");
        field.value = Some("hello world".into());
        field.actions = vec!["edit"];
        let mut button = item(8, Some(1), &[], "button");
        button.actions = vec!["click"];
        button.relations = vec![(Relation::LabelledBy, id(9))];
        let mut label = item(9, Some(1), &[], "text");
        label.name = "OK".into();
        snap(vec![item(1, None, &[2, 5, 6, 7, 8, 9], "group"), list, a, b, check, slider, field, button, label])
    }

    #[test]
    fn control_types() {
        let s = form();
        let ty = |n| control_type(s.get(id(n)).unwrap());
        assert_eq!(ty(2), (LIST, "list"));
        assert_eq!(ty(3), (LIST_ITEM, "list item"));
        assert_eq!(ty(5), (CHECK_BOX, "check box"));
        assert_eq!(ty(6), (SLIDER, "slider"));
        assert_eq!(ty(7), (EDIT, "edit"));
        assert_eq!(ty(8), (BUTTON, "button"));
        assert_eq!(control_type(&item(1, None, &[], "widget-x")), (CUSTOM, "widget-x"));
        let mut tree = item(1, None, &[], "tree");
        assert_eq!(control_type(&tree).0, TREE);
        tree.table.cols = Some(3);
        assert_eq!(control_type(&tree).0, DATA_GRID);
    }

    #[test]
    fn patterns_follow_the_node() {
        let s = form();
        let has = |n, p| supports(&s, s.get(id(n)).unwrap(), p);
        assert!(has(8, Pattern::Invoke) && !has(8, Pattern::Toggle));
        assert!(has(5, Pattern::Toggle) && !has(5, Pattern::Invoke));
        assert!(has(3, Pattern::SelectionItem) && !has(3, Pattern::Invoke));
        assert!(has(2, Pattern::Selection));
        assert!(has(6, Pattern::RangeValue) && !has(6, Pattern::Value));
        assert!(has(7, Pattern::Value) && has(7, Pattern::Text) && !has(7, Pattern::Invoke));
        assert!(has(9, Pattern::Text) && !has(9, Pattern::Value));
        assert!(!has(1, Pattern::ScrollItem) && has(8, Pattern::ScrollItem));
        for p in [Pattern::Invoke, Pattern::Text, Pattern::Table, Pattern::ScrollItem] {
            assert_eq!(Pattern::from_id(p.id()), Some(p));
        }
        assert_eq!(Pattern::from_id(10004), None);
    }

    #[test]
    fn properties() {
        let s = form();
        let p = |n, prop| property(&s, s.get(id(n)).unwrap(), prop);
        assert_eq!(p(2, P_NAME), Val::Str("Fruit".into()));
        assert_eq!(p(5, P_TOGGLE_STATE), Val::I32(TOGGLE_ON));
        assert_eq!(p(8, P_TOGGLE_STATE), Val::Empty);
        assert_eq!(p(3, P_IS_SELECTED), Val::Bool(true));
        assert_eq!(p(4, P_POSITION_IN_SET), Val::I32(2));
        assert_eq!(p(4, P_SIZE_OF_SET), Val::I32(2));
        assert_eq!(p(6, P_RANGE_VALUE), Val::F64(0.5));
        assert_eq!(p(6, P_RANGE_SMALL_CHANGE), Val::F64(0.01));
        assert_eq!(p(6, P_RANGE_LARGE_CHANGE), Val::F64(0.1));
        assert_eq!(p(7, P_VALUE_VALUE), Val::Str("hello world".into()));
        assert_eq!(p(7, P_VALUE_IS_READ_ONLY), Val::Bool(false));
        assert_eq!(p(8, P_LABELED_BY), Val::Element(id(9)));
        assert_eq!(p(8, P_IS_KEYBOARD_FOCUSABLE), Val::Bool(true));
        assert_eq!(p(1, P_IS_CONTROL_ELEMENT), Val::Bool(false));
        assert_eq!(p(6, P_ORIENTATION), Val::I32(ORIENTATION_HORIZONTAL));
        assert_eq!(p(8, P_AUTOMATION_ID), Val::Str("n8".into()));
        assert_eq!(runtime_id(AccessId { node: NodeId(0x1_0000_0002), part: 7 }), [3, 2, 1, 7, 0]);
        assert_eq!(selection_container(&s, s.get(id(3)).unwrap()), Some(id(2)));
    }

    #[test]
    fn requests() {
        let s = form();
        let it = |n| s.get(id(n)).unwrap();
        assert_eq!(invoke(it(8)), Some(Request::Click(id(8))));
        assert_eq!(toggle(it(5)), Some(Request::Click(id(5))));
        assert_eq!(select(it(4)), Some(Request::Click(id(4))));
        assert_eq!(set_value(it(7), "new"), Some(Request::SetText(id(7), "new".into())));
        assert_eq!(set_range_value(it(6), 3.0), Some(Request::SetValue(id(6), 1.0)));
        assert_eq!(set_value(it(6), "0.25"), Some(Request::SetValue(id(6), 0.25)));
        assert_eq!(select_text(it(7), 1, 3), Some(Request::Select(id(7), 1, 3)));
        assert_eq!(select_text(it(9), 1, 3), None);
        let mut off = it(8).clone();
        off.disabled = true;
        assert_eq!(invoke(&off), None);
        // a part runs its own actions
        let mut part = item(10, Some(1), &[], "treeitem");
        part.id.part = 4;
        part.actions = vec!["expand", "select"];
        part.expanded = Some(false);
        assert_eq!(select(&part), Some(Request::Part(part.id, "select")));
        assert_eq!(expand(&part, true), Some(Request::Expand(part.id, true)));
    }

    #[test]
    fn text_moves() {
        let s = "one two\nthree";
        assert_eq!(unit_range(s, None, 5, UNIT_WORD), (4, 8));
        assert_eq!(unit_range(s, None, 2, UNIT_LINE), (0, 8));
        assert_eq!(unit_range(s, None, 2, 6), (0, 13));
        assert_eq!(move_position(s, None, 0, UNIT_WORD, 2), (8, 2));
        assert_eq!(move_position(s, None, 0, UNIT_WORD, 9), (13, 3));
        assert_eq!(move_position(s, None, 13, UNIT_WORD, -1), (8, -1));
        assert_eq!(move_position(s, None, 5, UNIT_CHARACTER, -10), (0, -5));
        // a word range moves to the next word and covers it
        assert_eq!(move_range(s, None, (0, 4), UNIT_WORD, 1), ((4, 8), 1));
        // an empty range stays empty
        assert_eq!(move_range(s, None, (2, 2), UNIT_CHARACTER, 2), ((4, 4), 2));
        assert_eq!(move_range(s, None, (0, 4), UNIT_WORD, -1), ((0, 4), 0));
        assert_eq!(move_endpoint(s, None, (4, 8), false, UNIT_LINE, 1), ((4, 13), 1));
        assert_eq!(move_endpoint(s, None, (4, 8), true, UNIT_CHARACTER, 6), ((10, 10), 6));
        assert_eq!(expand_range(s, None, (9, 9), UNIT_LINE), (8, 13));
        assert_eq!(find_text(s, (0, 13), "T", false, true), Some((4, 5)));
        assert_eq!(find_text(s, (0, 13), "e", true, false), Some((12, 13)));
        assert_eq!(find_text(s, (0, 3), "two", false, false), None);
    }

    #[test]
    fn text_selection_and_rects() {
        let mut s = form();
        s.caret = Some(Caret { node: id(7), offset: 2, selection: (5, 2) });
        assert_eq!(text_selection(&s, s.get(id(7)).unwrap()), Some((2, 5)));
        assert_eq!(text_selection(&s, s.get(id(8)).unwrap()), None);
        let field = s.get(id(7)).unwrap();
        assert_eq!(range_rects(field, 0, 3), vec![field.bounds]);
        assert!(range_rects(field, 3, 3).is_empty());
        assert_eq!(to_screen(Rect::new(1.0, 2.0, 3.0, 4.0), 2.0, (100, 50)), [102.0, 54.0, 6.0, 8.0]);
        assert_eq!(to_window(102.0, 54.0, 2.0, (100, 50)), (1.0, 2.0));
    }

    #[test]
    fn events_for_changes() {
        let old = form();
        let mut items = old.items.clone();
        // the check box goes off, the second option is selected, the field
        // gets new text, the slider moves, a node goes away
        items[4].checked = Some(false);
        items[2].selected = false;
        items[3].selected = true;
        items[6].value = Some("hello".into());
        items[5].range = Some(Range { value: 0.75, min: 0.0, max: 1.0, step: 0.0 });
        items[0].children.retain(|&c| c != id(9));
        items.pop();
        let new = Snapshot::from_items(items, Some(id(7)), Some(Caret { node: id(7), offset: 5, selection: (5, 5) }));
        let ev = events(&old, &new, &crate::diff(&old, &new));
        let has = |e: &UiaEvent| ev.contains(e);
        assert!(has(&UiaEvent::Property { id: id(5), prop: P_TOGGLE_STATE, old: Val::I32(TOGGLE_ON), new: Val::I32(TOGGLE_OFF) }));
        assert!(has(&UiaEvent::Property { id: id(4), prop: P_IS_SELECTED, old: Val::Bool(false), new: Val::Bool(true) }));
        assert!(has(&UiaEvent::Event(id(4), E_ELEMENT_SELECTED)));
        assert!(has(&UiaEvent::Property { id: id(6), prop: P_RANGE_VALUE, old: Val::F64(0.5), new: Val::F64(0.75) }));
        assert!(has(&UiaEvent::Event(id(7), E_TEXT_CHANGED)));
        assert!(has(&UiaEvent::Property { id: id(7), prop: P_VALUE_VALUE, old: Val::Str("hello world".into()), new: Val::Str("hello".into()) }));
        assert!(has(&UiaEvent::ChildRemoved { parent: Some(id(1)), child: id(9) }));
        assert!(has(&UiaEvent::Focus(id(7))));
        assert_eq!(ev.iter().filter(|e| **e == UiaEvent::Event(id(7), E_TEXT_SELECTION_CHANGED)).count(), 1);
        // the focus comes after the structure and property events
        let at = |e: &UiaEvent| ev.iter().position(|x| x == e).unwrap();
        assert!(at(&UiaEvent::Focus(id(7))) > at(&UiaEvent::ChildRemoved { parent: Some(id(1)), child: id(9) }));
    }

    #[test]
    fn announcements_and_bulk_changes() {
        let old = snap(vec![item(1, None, &[], "group")]);
        let mut root = item(1, None, &[2, 3, 4, 5, 6], "group");
        root.children.push(id(7));
        let mut alert = item(2, Some(1), &[], "alert");
        alert.name = "Saved".into();
        let mut items = vec![root, alert];
        items.extend((3..=7).map(|n| item(n, Some(1), &[], "text")));
        let new = snap(items);
        let ev = events(&old, &new, &crate::diff(&old, &new));
        assert!(ev.contains(&UiaEvent::ChildrenInvalidated(Some(id(1)))));
        assert!(ev.contains(&UiaEvent::Notify { id: id(2), text: "Saved".into(), assertive: true }));
        assert_eq!(property(&new, new.get(id(2)).unwrap(), P_LIVE_SETTING), Val::I32(LIVE_ASSERTIVE));
    }

    /// A login form as a password manager finds it: two edits, the
    /// second with IsPassword, both with a Value pattern that takes text;
    /// the password's Value is mask dots. A readonly field cannot be set.
    #[test]
    fn password_fields() {
        let mut user = item(2, Some(1), &[], "textbox");
        (user.name, user.value, user.actions) = ("User name".into(), Some("ada".into()), vec!["edit"]);
        let mut pass = item(3, Some(1), &[], "textbox");
        (pass.name, pass.value, pass.actions, pass.protected) = ("Password".into(), Some("\u{2022}\u{2022}\u{2022}".into()), vec!["edit"], true);
        let mut code = item(4, Some(1), &[], "textbox");
        (code.value, code.actions, code.readonly) = (Some("1234".into()), vec!["edit"], true);
        let s = snap(vec![item(1, None, &[2, 3, 4], "group"), user, pass, code]);
        let p = |n, prop| property(&s, s.get(id(n)).unwrap(), prop);
        assert_eq!(control_type(s.get(id(3)).unwrap()), (EDIT, "edit"));
        assert_eq!((p(2, P_IS_PASSWORD), p(3, P_IS_PASSWORD)), (Val::Bool(false), Val::Bool(true)));
        assert_eq!(p(2, P_VALUE_VALUE), Val::Str("ada".into()));
        assert_eq!(p(3, P_VALUE_VALUE), Val::Str("\u{2022}\u{2022}\u{2022}".into()));
        assert_eq!((p(3, P_VALUE_IS_READ_ONLY), p(4, P_VALUE_IS_READ_ONLY)), (Val::Bool(false), Val::Bool(true)));
        assert!(supports(&s, s.get(id(3)).unwrap(), Pattern::Value));
        assert_eq!(set_value(s.get(id(3)).unwrap(), "s3cret"), Some(Request::SetText(id(3), "s3cret".into())));
        assert_eq!(set_value(s.get(id(4)).unwrap(), "9"), None, "readonly");

        // a field that becomes a password says so
        let mut shown = s.clone();
        shown.items.iter_mut().find(|i| i.id == id(3)).unwrap().protected = false;
        let events = events(&shown, &s, &crate::diff(&shown, &s));
        assert!(events.iter().any(|e| matches!(e, UiaEvent::Property { prop: P_IS_PASSWORD, new: Val::Bool(true), .. })), "{events:?}");
    }
}
