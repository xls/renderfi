//! AT-SPI numbers: roles, states, relations, coordinate types, text units.

use crate::Item;
use crate::text::Unit;

// roles (AtspiRole)
pub const ROLE_ALERT: u32 = 2;
pub const ROLE_CHECK_BOX: u32 = 7;
pub const ROLE_CHECK_MENU_ITEM: u32 = 8;
pub const ROLE_COMBO_BOX: u32 = 11;
pub const ROLE_DIALOG: u32 = 16;
pub const ROLE_FRAME: u32 = 23;
pub const ROLE_IMAGE: u32 = 27;
pub const ROLE_LABEL: u32 = 29;
pub const ROLE_LIST: u32 = 31;
pub const ROLE_LIST_ITEM: u32 = 32;
pub const ROLE_MENU: u32 = 33;
pub const ROLE_MENU_BAR: u32 = 34;
pub const ROLE_MENU_ITEM: u32 = 35;
pub const ROLE_PAGE_TAB: u32 = 37;
pub const ROLE_PAGE_TAB_LIST: u32 = 38;
pub const ROLE_PANEL: u32 = 39;
pub const ROLE_PASSWORD_TEXT: u32 = 40;
pub const ROLE_PROGRESS_BAR: u32 = 42;
pub const ROLE_PUSH_BUTTON: u32 = 43;
pub const ROLE_RADIO_BUTTON: u32 = 44;
pub const ROLE_SCROLL_BAR: u32 = 48;
pub const ROLE_SEPARATOR: u32 = 50;
pub const ROLE_SLIDER: u32 = 51;
pub const ROLE_SPIN_BUTTON: u32 = 52;
pub const ROLE_STATUS_BAR: u32 = 54;
pub const ROLE_TABLE: u32 = 55;
pub const ROLE_TABLE_CELL: u32 = 56;
pub const ROLE_TABLE_COLUMN_HEADER: u32 = 57;
pub const ROLE_TABLE_ROW_HEADER: u32 = 58;
pub const ROLE_TERMINAL: u32 = 60;
pub const ROLE_TEXT: u32 = 61;
pub const ROLE_TOGGLE_BUTTON: u32 = 62;
pub const ROLE_TOOL_BAR: u32 = 63;
pub const ROLE_TOOL_TIP: u32 = 64;
pub const ROLE_TREE: u32 = 65;
pub const ROLE_TREE_TABLE: u32 = 66;
pub const ROLE_UNKNOWN: u32 = 67;
pub const ROLE_APPLICATION: u32 = 75;
pub const ROLE_ENTRY: u32 = 79;
pub const ROLE_HEADING: u32 = 83;
pub const ROLE_LINK: u32 = 88;
pub const ROLE_TABLE_ROW: u32 = 90;
pub const ROLE_TREE_ITEM: u32 = 91;
pub const ROLE_LIST_BOX: u32 = 98;
pub const ROLE_MATH: u32 = 113;

/// The AT-SPI role of a renderfi role.
pub fn role(item: &Item) -> u32 {
    match item.role.as_str() {
        "button" => ROLE_PUSH_BUTTON,
        "text" => ROLE_LABEL,
        "heading" => ROLE_HEADING,
        "textbox" | "searchbox" if item.protected => ROLE_PASSWORD_TEXT,
        "textbox" if item.multiline => ROLE_TEXT,
        "textbox" | "searchbox" => ROLE_ENTRY,
        "checkbox" => ROLE_CHECK_BOX,
        "switch" => ROLE_TOGGLE_BUTTON,
        "slider" => ROLE_SLIDER,
        "scrollbar" => ROLE_SCROLL_BAR,
        "spinbutton" => ROLE_SPIN_BUTTON,
        "combobox" => ROLE_COMBO_BOX,
        "listbox" => ROLE_LIST_BOX,
        "option" | "listitem" => ROLE_LIST_ITEM,
        "list" => ROLE_LIST,
        "tab" => ROLE_PAGE_TAB,
        "tablist" => ROLE_PAGE_TAB_LIST,
        "tabpanel" | "group" | "radiogroup" | "navigation" | "region" | "complementary" => ROLE_PANEL,
        "table" | "grid" => ROLE_TABLE,
        "treegrid" => ROLE_TREE_TABLE,
        "tree" if item.is_table() => ROLE_TREE_TABLE,
        "row" => ROLE_TABLE_ROW,
        "columnheader" => ROLE_TABLE_COLUMN_HEADER,
        "rowheader" => ROLE_TABLE_ROW_HEADER,
        "radio" => ROLE_RADIO_BUTTON,
        "progressbar" => ROLE_PROGRESS_BAR,
        "separator" => ROLE_SEPARATOR,
        "menubar" => ROLE_MENU_BAR,
        "menu" => ROLE_MENU,
        "menuitem" if item.checked.is_some() => ROLE_CHECK_MENU_ITEM,
        "menuitem" => ROLE_MENU_ITEM,
        "dialog" => ROLE_DIALOG,
        "alertdialog" | "alert" => ROLE_ALERT,
        "tooltip" => ROLE_TOOL_TIP,
        "image" => ROLE_IMAGE,
        "toolbar" => ROLE_TOOL_BAR,
        "statusbar" | "status" => ROLE_STATUS_BAR,
        "splitter" => ROLE_SEPARATOR,
        "tree" => ROLE_TREE,
        "treeitem" => ROLE_TREE_ITEM,
        "link" => ROLE_LINK,
        "math" => ROLE_MATH,
        "cell" | "gridcell" => ROLE_TABLE_CELL,
        "terminal" => ROLE_TERMINAL,
        _ => ROLE_UNKNOWN,
    }
}

/// The English role name (AT-SPI's own names).
pub fn role_name(role: u32) -> &'static str {
    match role {
        ROLE_ALERT => "alert",
        ROLE_CHECK_BOX => "check box",
        ROLE_CHECK_MENU_ITEM => "check menu item",
        ROLE_COMBO_BOX => "combo box",
        ROLE_DIALOG => "dialog",
        ROLE_FRAME => "frame",
        ROLE_IMAGE => "image",
        ROLE_LABEL => "label",
        ROLE_LIST => "list",
        ROLE_LIST_ITEM => "list item",
        ROLE_MENU => "menu",
        ROLE_MENU_BAR => "menu bar",
        ROLE_MENU_ITEM => "menu item",
        ROLE_PAGE_TAB => "page tab",
        ROLE_PAGE_TAB_LIST => "page tab list",
        ROLE_PANEL => "panel",
        ROLE_PASSWORD_TEXT => "password text",
        ROLE_PUSH_BUTTON => "push button",
        ROLE_PROGRESS_BAR => "progress bar",
        ROLE_RADIO_BUTTON => "radio button",
        ROLE_SCROLL_BAR => "scroll bar",
        ROLE_SEPARATOR => "separator",
        ROLE_SLIDER => "slider",
        ROLE_SPIN_BUTTON => "spin button",
        ROLE_STATUS_BAR => "status bar",
        ROLE_TABLE => "table",
        ROLE_TABLE_CELL => "table cell",
        ROLE_TABLE_COLUMN_HEADER => "column header",
        ROLE_TABLE_ROW_HEADER => "row header",
        ROLE_TREE_TABLE => "tree table",
        ROLE_TABLE_ROW => "table row",
        ROLE_TERMINAL => "terminal",
        ROLE_TEXT => "text",
        ROLE_TOGGLE_BUTTON => "toggle button",
        ROLE_TOOL_BAR => "tool bar",
        ROLE_TOOL_TIP => "tool tip",
        ROLE_TREE => "tree",
        ROLE_APPLICATION => "application",
        ROLE_ENTRY => "entry",
        ROLE_HEADING => "heading",
        ROLE_LINK => "link",
        ROLE_TREE_ITEM => "tree item",
        ROLE_LIST_BOX => "list box",
        ROLE_MATH => "math",
        _ => "unknown",
    }
}

// states (AtspiStateType): bit numbers in the 64-bit state set
pub const ACTIVE: u32 = 1;
pub const CHECKED: u32 = 4;
pub const COLLAPSED: u32 = 5;
pub const EDITABLE: u32 = 7;
pub const ENABLED: u32 = 8;
pub const EXPANDABLE: u32 = 9;
pub const EXPANDED: u32 = 10;
pub const FOCUSABLE: u32 = 11;
pub const FOCUSED: u32 = 12;
pub const HORIZONTAL: u32 = 14;
pub const MULTI_LINE: u32 = 17;
pub const RESIZABLE: u32 = 21;
pub const SELECTABLE: u32 = 22;
pub const SELECTED: u32 = 23;
pub const SENSITIVE: u32 = 24;
pub const SHOWING: u32 = 25;
pub const SINGLE_LINE: u32 = 26;
pub const VERTICAL: u32 = 29;
pub const VISIBLE: u32 = 30;
pub const SELECTABLE_TEXT: u32 = 38;
pub const CHECKABLE: u32 = 41;

/// The names of the states, by bit number, for `StateChanged` events.
const STATE_NAMES: [&str; 44] = [
    "invalid", "active", "armed", "busy", "checked", "collapsed", "defunct", "editable", "enabled", "expandable", "expanded",
    "focusable", "focused", "has-tooltip", "horizontal", "iconified", "modal", "multi-line", "multiselectable", "opaque",
    "pressed", "resizable", "selectable", "selected", "sensitive", "showing", "single-line", "stale", "transient", "vertical",
    "visible", "manages-descendants", "indeterminate", "required", "truncated", "animated", "invalid-entry",
    "supports-autocompletion", "selectable-text", "is-default", "visited", "checkable", "has-popup", "read-only",
];

pub fn state_name(bit: u32) -> &'static str {
    STATE_NAMES.get(bit as usize).copied().unwrap_or("invalid")
}

pub const fn bit(state: u32) -> u64 {
    1 << state
}

/// The state set of a node.
pub fn states(item: &Item) -> u64 {
    let mut s = 0;
    if !item.disabled {
        s |= bit(ENABLED) | bit(SENSITIVE);
    }
    if item.bounds.width > 0.0 && item.bounds.height > 0.0 {
        s |= bit(VISIBLE) | bit(SHOWING);
    }
    if item.focusable() {
        s |= bit(FOCUSABLE);
    }
    if item.focused {
        s |= bit(FOCUSED);
    }
    if let Some(c) = item.checked {
        s |= bit(CHECKABLE) | if c { bit(CHECKED) } else { 0 };
    }
    if let Some(e) = item.expanded {
        s |= bit(EXPANDABLE) | if e { bit(EXPANDED) } else { bit(COLLAPSED) };
    }
    if matches!(item.role.as_str(), "listitem" | "option" | "treeitem" | "tab" | "cell" | "gridcell" | "row") {
        s |= bit(SELECTABLE);
    }
    if item.selected {
        s |= bit(SELECTED);
    }
    if item.is_text_field() {
        s |= bit(SELECTABLE_TEXT) | if item.multiline { bit(MULTI_LINE) } else { bit(SINGLE_LINE) };
        if item.writable() {
            s |= bit(EDITABLE);
        }
    }
    if matches!(item.role.as_str(), "slider" | "scrollbar") {
        s |= bit(if item.vertical { VERTICAL } else { HORIZONTAL });
    }
    s
}

/// The state set as AT-SPI sends it: two 32-bit words.
pub fn state_words(s: u64) -> [u32; 2] {
    [s as u32, (s >> 32) as u32]
}

// relations (AtspiRelationType)
pub const RELATION_LABEL_FOR: u32 = 1;
pub const RELATION_LABELLED_BY: u32 = 2;
pub const RELATION_CONTROLLER_FOR: u32 = 3;
pub const RELATION_CONTROLLED_BY: u32 = 4;
pub const RELATION_MEMBER_OF: u32 = 5;
pub const RELATION_DESCRIPTION_FOR: u32 = 17;
pub const RELATION_DESCRIBED_BY: u32 = 18;

// coordinate types (AtspiCoordType)
pub const COORDS_SCREEN: u32 = 0;
pub const COORDS_WINDOW: u32 = 1;
pub const COORDS_PARENT: u32 = 2;

// layers
pub const LAYER_WIDGET: u32 = 3;
pub const LAYER_WINDOW: u32 = 7;

/// Text units: `GetTextAtOffset` boundary types (0 char, 1/2 word, 3/4
/// sentence, 5/6 line).
pub fn boundary_unit(b: u32) -> Unit {
    match b {
        0 => Unit::Char,
        1 | 2 => Unit::Word,
        3 | 4 => Unit::Sentence,
        _ => Unit::Line,
    }
}

/// Text units: `GetStringAtOffset` granularity (0 char, 1 word, 2
/// sentence, 3 line, 4 paragraph).
pub fn granularity_unit(g: u32) -> Unit {
    match g {
        0 => Unit::Char,
        1 => Unit::Word,
        2 => Unit::Sentence,
        _ => Unit::Line,
    }
}

/// The politeness of an `Announcement` event (`AtspiLive`).
pub const LIVE_POLITE: i32 = 1;
pub const LIVE_ASSERTIVE: i32 = 2;
