//! What NSAccessibility (VoiceOver) says for a node, without OS code, so
//! it is tested on every OS. `macos.rs` turns these answers into AppKit
//! calls.
//!
//! - [`role`]: the NSAccessibility role and subrole of a renderfi role.
//! - [`name_as`], [`value`], [`limits`]: where the name goes, the value.
//! - [`action`] and the `set_*` functions: the [`Request`] that a
//!   VoiceOver action or a new attribute value makes (None: not allowed).
//! - [`notes`]: the notifications for the changes between two snapshots.
//! - [`to_screen`], [`from_screen`]: window rectangles to screen points
//!   (y up) and back.
//! - UTF-16 offsets (AppKit's `NSRange`) to characters (the snapshot's
//!   offsets) and back; lines; tables and outline rows.

use crate::text;
use crate::{AccessId, Change, Item, Live, Request, Snapshot};
use renderfi::Rect;

/// The NSAccessibility role and subrole of an item. Roles are the
/// `NSAccessibility...Role` strings; a few (`AXHeading`, the `AXApplication...`
/// and landmark subroles) are the ones browsers use for the same ARIA roles.
pub fn role(item: &Item) -> (&'static str, Option<&'static str>) {
    let plain = |r: &'static str| (r, None);
    match item.role.as_str() {
        // a button that opens and closes a section (an accordion header)
        "button" if item.expanded.is_some() => plain("AXDisclosureTriangle"),
        "button" => plain("AXButton"),
        "text" => plain("AXStaticText"),
        "heading" => plain("AXHeading"),
        // a password field, as NSSecureTextField: password managers
        // look for this subrole
        "textbox" | "searchbox" if item.protected => ("AXTextField", Some("AXSecureTextField")),
        "textbox" | "terminal" if item.multiline || item.role == "terminal" => plain("AXTextArea"),
        "textbox" => plain("AXTextField"),
        "searchbox" => ("AXTextField", Some("AXSearchField")),
        "checkbox" => plain("AXCheckBox"),
        "switch" => ("AXCheckBox", Some("AXSwitch")),
        "radio" => plain("AXRadioButton"),
        "radiogroup" => plain("AXRadioGroup"),
        "slider" => plain("AXSlider"),
        "scrollbar" => plain("AXScrollBar"),
        "spinbutton" => plain("AXIncrementor"),
        "progressbar" => plain("AXProgressIndicator"),
        // a combo box you can type in, else a pop-up button
        "combobox" if item.actions.contains(&"edit") => plain("AXComboBox"),
        "combobox" => plain("AXPopUpButton"),
        "list" | "listbox" => plain("AXList"),
        "option" => plain("AXStaticText"),
        "listitem" => plain("AXGroup"),
        "tab" => ("AXRadioButton", Some("AXTabButton")),
        "tablist" => plain("AXTabGroup"),
        "tabpanel" => ("AXGroup", Some("AXTabPanel")),
        "table" | "grid" => plain("AXTable"),
        "tree" | "treegrid" => plain("AXOutline"),
        "row" => ("AXRow", Some("AXTableRow")),
        "treeitem" => ("AXRow", Some("AXOutlineRow")),
        "cell" | "gridcell" | "columnheader" | "rowheader" => plain("AXCell"),
        "menubar" => plain("AXMenuBar"),
        "menu" => plain("AXMenu"),
        "menuitem" => plain("AXMenuItem"),
        "toolbar" => plain("AXToolbar"),
        "separator" | "splitter" => plain("AXSplitter"),
        "link" => plain("AXLink"),
        "image" => plain("AXImage"),
        "dialog" => ("AXGroup", Some("AXApplicationDialog")),
        "alertdialog" => ("AXGroup", Some("AXApplicationAlertDialog")),
        "alert" => ("AXGroup", Some("AXApplicationAlert")),
        "status" | "statusbar" => ("AXGroup", Some("AXApplicationStatus")),
        "log" => ("AXGroup", Some("AXApplicationLog")),
        "tooltip" => ("AXGroup", Some("AXUserInterfaceTooltip")),
        "navigation" => ("AXGroup", Some("AXLandmarkNavigation")),
        "region" => ("AXGroup", Some("AXLandmarkRegion")),
        "complementary" => ("AXGroup", Some("AXLandmarkComplementary")),
        "math" => ("AXGroup", Some("AXDocumentMath")),
        _ => plain("AXGroup"),
    }
}

/// The English role description, for the roles AppKit has no words for
/// (`NSAccessibilityRoleDescription` gives an empty string for them).
pub fn role_words(item: &Item) -> &'static str {
    match item.role.as_str() {
        "heading" => "heading",
        "dialog" => "dialog",
        "alertdialog" => "alert dialog",
        "alert" => "alert",
        "status" | "statusbar" => "status",
        "log" => "log",
        "tooltip" => "help tag",
        "navigation" => "navigation",
        "region" => "region",
        "complementary" => "complementary",
        "tabpanel" => "tab panel",
        "math" => "math",
        "terminal" => "terminal",
        _ => "",
    }
}

/// Where an item's name goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameAs {
    /// `accessibilityLabel` (most items).
    Label,
    /// `accessibilityTitle` (headings).
    Title,
    /// `accessibilityValue`: static text says its text as its value.
    Value,
}

pub fn name_as(item: &Item) -> NameAs {
    match item.role.as_str() {
        "text" | "option" => NameAs::Value,
        "heading" => NameAs::Title,
        _ => NameAs::Label,
    }
}

/// An `accessibilityValue`: an `NSNumber` or an `NSString`.
#[derive(Clone, Debug, PartialEq)]
pub enum Val<'a> {
    Number(f64),
    Text(&'a str),
}

/// The value an item reports: 0 or 1 for things that are on or off, the
/// number of a slider, the text of a field or of static text.
pub fn value(item: &Item) -> Option<Val<'_>> {
    let on = |b: bool| Some(Val::Number(if b { 1.0 } else { 0.0 }));
    match item.role.as_str() {
        "checkbox" | "switch" | "radio" => return on(item.checked == Some(true)),
        "tab" => return on(item.selected),
        "button" if item.expanded.is_some() => return on(item.expanded == Some(true)),
        "text" | "option" => return Some(Val::Text(&item.name)),
        _ => {}
    }
    if item.text_in_value() {
        return Some(Val::Text(item.value.as_deref().unwrap_or("")));
    }
    if let Some(r) = item.range {
        return Some(Val::Number(r.value));
    }
    item.value.as_deref().map(Val::Text)
}

/// The smallest and largest value, when the item has a range that is set
/// (the snapshot uses `f64::MIN`..`f64::MAX` for "not known").
pub fn limits(item: &Item) -> Option<(f64, f64)> {
    item.range.filter(|r| r.min > f64::MIN && r.max < f64::MAX).map(|r| (r.min, r.max))
}

/// The actions of the NSAccessibility protocol (`accessibilityPerform...`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Press,
    Increment,
    Decrement,
    ShowMenu,
    Cancel,
}

/// The renderfi action names of a native widget's part that mean "press".
const PART_PRESS: [&str; 4] = ["click", "select", "activate", "press"];

/// The request a VoiceOver action makes; None when the item does not have
/// the action (it is then not listed).
pub fn action(item: &Item, act: Act) -> Option<Request> {
    let id = item.id;
    if item.disabled {
        return None;
    }
    let has = |a: &str| item.actions.contains(&a);
    if id.part != 0 {
        // a native widget's part keeps its own action names
        let name = match act {
            Act::Press => item.actions.iter().find(|a| PART_PRESS.contains(a)).copied(),
            Act::Increment => item.actions.iter().find(|a| **a == "increment").copied(),
            Act::Decrement => item.actions.iter().find(|a| **a == "decrement").copied(),
            Act::ShowMenu | Act::Cancel => None,
        };
        if let Some(name) = name {
            return Some(Request::Part(id, name));
        }
    }
    match act {
        Act::Press if has("click") => Some(Request::Click(id)),
        Act::Press => item.expanded.map(|open| Request::Expand(id, !open)),
        Act::Increment | Act::Decrement => step(item, act == Act::Increment),
        // a closed pop-up (a combo box) opens; rows open with "disclosed"
        Act::ShowMenu if !item.is_row() && item.expanded == Some(false) => Some(Request::Expand(id, true)),
        Act::Cancel if !item.is_row() && item.expanded == Some(true) => Some(Request::Expand(id, false)),
        _ => None,
    }
}

/// One step of a slider or spin button (as the arrow keys), or of a
/// scroll bar (a tenth of its range, as it has no keys).
fn step(item: &Item, up: bool) -> Option<Request> {
    match item.role.as_str() {
        "slider" | "spinbutton" => Some(Request::Step(item.id, up)),
        "scrollbar" => {
            let (min, max) = limits(item)?;
            let r = item.range?;
            let by = if r.step > 0.0 { r.step } else { (max - min) / 10.0 };
            let v = if up { r.value + by } else { r.value - by };
            // (max then min, not clamp: an app's range can have min above max)
            Some(Request::SetValue(item.id, v.max(min).min(max)))
        }
        _ => None,
    }
}

/// `setAccessibilityFocused:YES`.
pub fn set_focused(item: &Item) -> Option<Request> {
    (item.focusable() && !item.disabled).then_some(Request::Focus(item.id))
}

/// `setAccessibilityValue:`: a field takes text, a slider or scroll bar a
/// number (kept in its range).
pub fn set_value(item: &Item, v: Val<'_>) -> Option<Request> {
    if item.disabled {
        return None;
    }
    match v {
        Val::Text(t) if item.writable() => Some(Request::SetText(item.id, t.to_string())),
        Val::Number(n) if item.range.is_some() && item.role != "progressbar" => {
            let n = limits(item).map_or(n, |(a, b)| n.max(a).min(b));
            Some(Request::SetValue(item.id, n))
        }
        _ => None,
    }
}

/// Can VoiceOver set the value? (What `isAccessibilitySelectorAllowed:`
/// says for `setAccessibilityValue:`.)
pub fn value_settable(item: &Item) -> bool {
    !item.disabled && (item.writable() || (item.range.is_some() && item.role != "progressbar"))
}

/// `setAccessibilitySelectedTextRange:` (characters `a..b`).
pub fn set_text_selection(item: &Item, a: usize, b: usize) -> Option<Request> {
    (item.is_text_field() && !item.disabled).then_some(Request::Select(item.id, a.min(b), a.max(b)))
}

/// `setAccessibilityExpanded:` and `setAccessibilityDisclosed:`.
pub fn set_expanded(item: &Item, open: bool) -> Option<Request> {
    (item.expanded.is_some() && !item.disabled).then_some(Request::Expand(item.id, open))
}

/// `setAccessibilitySelected:`: selecting an item clicks it, as a user
/// would (lists, tabs, rows); unselecting is not offered.
pub fn set_selected(item: &Item, on: bool) -> Option<Request> {
    if !on || item.selected || item.disabled {
        return None;
    }
    action(item, Act::Press).or_else(|| item.focusable().then_some(Request::Click(item.id)))
}

/// A notification to post (`NSAccessibility...Notification`).
#[derive(Clone, Debug, PartialEq)]
pub enum Note {
    FocusedUIElementChanged(AccessId),
    ValueChanged(AccessId),
    TitleChanged(AccessId),
    /// Children came or went under this item (None: the window's root).
    LayoutChanged(Option<AccessId>),
    Created(AccessId),
    SelectedChildrenChanged(AccessId),
    SelectedRowsChanged(AccessId),
    SelectedTextChanged(AccessId),
    RowExpanded(AccessId),
    RowCollapsed(AccessId),
    /// `NSAccessibilityAnnouncementRequestedNotification`; `high` is
    /// `NSAccessibilityPriorityHigh` (an assertive live region), else
    /// medium.
    Announcement { text: String, high: bool },
}

/// The notifications for `changes` (from [`crate::diff`] of `old` and
/// `new`), each once, in the order of the changes. `UIElementDestroyed`
/// is not here: only the backend knows which elements it made ([`gone`]).
pub fn notes(old: &Snapshot, new: &Snapshot, changes: &[Change]) -> Vec<Note> {
    let mut out: Vec<Note> = Vec::new();
    let mut add = |n: Note| {
        if !out.contains(&n) {
            out.push(n);
        }
    };
    for c in changes {
        match c {
            Change::Children { parent, added, .. } => {
                add(Note::LayoutChanged(*parent));
                for &(_, id) in added {
                    add(Note::Created(id));
                }
            }
            Change::Name(id) => match new.get(*id).map(name_as) {
                Some(NameAs::Value) => add(Note::ValueChanged(*id)),
                Some(_) => add(Note::TitleChanged(*id)),
                None => {}
            },
            Change::Role(id) => add(Note::LayoutChanged(Some(*id))),
            Change::Value(id) => add(Note::ValueChanged(*id)),
            Change::States(id) => {
                let (Some(o), Some(n)) = (old.get(*id), new.get(*id)) else { continue };
                if o.expanded != n.expanded && n.is_row() {
                    add(if n.expanded == Some(true) { Note::RowExpanded(*id) } else { Note::RowCollapsed(*id) });
                } else if o.checked != n.checked || o.expanded != n.expanded || (o.selected != n.selected && n.role == "tab") {
                    // on and off is the value of a check box, radio, tab, disclosure
                    add(Note::ValueChanged(*id));
                }
            }
            Change::Selection(id) => {
                add(Note::SelectedChildrenChanged(*id));
                if new.get(*id).is_some_and(|i| i.is_table() || i.role == "tree") {
                    add(Note::SelectedRowsChanged(*id));
                }
            }
            Change::Focus { new: Some(n), .. } => add(Note::FocusedUIElementChanged(*n)),
            Change::Caret(id) | Change::TextSelection(id) => add(Note::SelectedTextChanged(*id)),
            Change::Announce { text, live, .. } => add(Note::Announcement { text: text.clone(), high: *live == Live::Assertive }),
            Change::Focus { new: None, .. } | Change::Description(_) | Change::Bounds(_) => {}
        }
    }
    out
}

/// Which of the elements made so far (`made`) have no item in `new` any
/// more: they get `UIElementDestroyed` and are let go.
pub fn gone(made: impl Iterator<Item = AccessId>, new: &Snapshot) -> Vec<AccessId> {
    made.filter(|&id| new.get(id).is_none() || new.root().is_some_and(|r| r.id == id)).collect()
}

/// A rectangle in window coordinates (logical px, y down; the content
/// view is flipped and a point is one logical px) on the screen in points
/// with y up. `view` is the content view's rectangle on the screen (x, y
/// of its bottom left corner, width, height).
pub fn to_screen(r: Rect, view: (f64, f64, f64, f64)) -> (f64, f64, f64, f64) {
    let (vx, vy, _, vh) = view;
    let (x, y, w, h) = (r.x as f64, r.y as f64, r.width as f64, r.height as f64);
    (vx + x, vy + vh - (y + h), w, h)
}

/// A screen point (y up) in window coordinates (logical px, y down).
pub fn from_screen(x: f64, y: f64, view: (f64, f64, f64, f64)) -> (f32, f32) {
    let (vx, vy, _, vh) = view;
    ((x - vx) as f32, (vy + vh - y) as f32)
}

/// The length of `s` in UTF-16 units.
pub fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// The UTF-16 offset of character `c` (the length past the end).
pub fn utf16_of(s: &str, c: usize) -> usize {
    s.chars().take(c).map(char::len_utf16).sum()
}

/// The character at UTF-16 offset `u`; an offset inside a surrogate pair
/// moves to the end of that character. Past the end: the character count.
pub fn char_of_utf16(s: &str, u: usize) -> usize {
    let mut seen = 0;
    for (i, ch) in s.chars().enumerate() {
        if seen >= u {
            return i;
        }
        seen += ch.len_utf16();
    }
    text::char_count(s)
}

/// Characters `a..b` as an `NSRange` (location, length) in UTF-16 units.
pub fn to_utf16_range(s: &str, a: usize, b: usize) -> (usize, usize) {
    let (x, y) = (utf16_of(s, a.min(b)), utf16_of(s, a.max(b)));
    (x, y - x)
}

/// An `NSRange` (location, length in UTF-16 units) as characters `a..b`,
/// kept inside the text.
pub fn from_utf16_range(s: &str, location: usize, length: usize) -> (usize, usize) {
    (char_of_utf16(s, location), char_of_utf16(s, location.saturating_add(length)))
}

/// The lines of an item's text as character ranges that cover it all: as
/// drawn when the layout is known, else split after each `\n`. Text that
/// ends with `\n` has an empty last line (where the caret goes).
pub fn lines(item: &Item) -> Vec<(usize, usize)> {
    let s = item.text().unwrap_or("");
    if let Some(g) = &item.geometry {
        return g.lines(s);
    }
    let mut out = Vec::new();
    let mut start = 0;
    let mut n = 0;
    for ch in s.chars() {
        n += 1;
        if ch == '\n' {
            out.push((start, n));
            start = n;
        }
    }
    out.push((start, n));
    out
}

/// The line that holds character `offset` (the last line past the end).
pub fn line_of(lines: &[(usize, usize)], offset: usize) -> usize {
    lines.partition_point(|l| l.0 <= offset).saturating_sub(1)
}

/// The selected characters of a field (start <= end; equal: the caret),
/// or a terminal's caret.
pub fn selection(snap: &Snapshot, item: &Item) -> Option<(usize, usize)> {
    match snap.caret.filter(|c| c.node == item.id) {
        Some(c) => Some((c.selection.0.min(c.selection.1), c.selection.0.max(c.selection.1))),
        None => item.caret.map(|o| (o, o)),
    }
}

/// The caret of a field or terminal, in characters.
pub fn caret(snap: &Snapshot, item: &Item) -> Option<usize> {
    snap.caret.filter(|c| c.node == item.id).map(|c| c.offset).or(item.caret)
}

/// The rows of a table or outline (`accessibilityRows`): a table's row
/// objects, or every tree item of a tree in tree order (an outline lists
/// its rows flat; [`Item::level`] says how deep each one is).
pub fn rows(snap: &Snapshot, item: &Item) -> Vec<AccessId> {
    if item.is_table() {
        return snap.table(item.id).map(|t| t.row_items.iter().map(|r| r.1).collect()).unwrap_or_default();
    }
    if item.role != "tree" {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut stack: Vec<AccessId> = item.children.iter().rev().copied().collect();
    while let Some(c) = stack.pop() {
        let Some(i) = snap.get(c) else { continue };
        if i.role == "tree" || i.is_table() {
            continue;
        }
        if i.role == "treeitem" {
            out.push(i.id);
        }
        stack.extend(i.children.iter().rev());
    }
    out
}

/// The number of rows and columns of a table or outline.
pub fn table_size(snap: &Snapshot, item: &Item) -> Option<(usize, usize)> {
    if let Some(t) = snap.table(item.id) {
        return Some((t.rows as usize, t.cols as usize));
    }
    (item.role == "tree").then(|| (rows(snap, item).len(), 1))
}

/// The table or outline a row or cell is in.
fn container<'a>(snap: &'a Snapshot, item: &Item) -> Option<&'a Item> {
    snap.ancestor(item.id, |a| a.is_table() || a.role == "tree")
}

/// The index of a row among the rows of its table or outline
/// (`accessibilityIndex`).
pub fn row_index(snap: &Snapshot, item: &Item) -> Option<usize> {
    if !item.is_row() {
        return None;
    }
    let top = container(snap, item)?;
    match snap.table(top.id) {
        Some(t) => t.row_items.iter().find(|r| r.1 == item.id).map(|r| r.0 as usize),
        None => rows(snap, top).iter().position(|&r| r == item.id),
    }
}

/// The (row, column) of a cell; a column header is in row 0.
pub fn cell_place(snap: &Snapshot, item: &Item) -> Option<(usize, usize)> {
    if !item.is_cell() {
        return None;
    }
    let t = snap.table(snap.table_of(item.id)?.id)?;
    t.position(item.id).map(|(r, c)| (if r == u32::MAX { 0 } else { r as usize }, c as usize))
}

/// The cell at a row and column of a table.
pub fn cell_at(snap: &Snapshot, item: &Item, row: usize, col: usize) -> Option<AccessId> {
    snap.table(item.id)?.cell_at(row as u32, col as u32)
}

/// `accessibilityDisclosureLevel` of a tree row: 0 at the top.
pub fn disclosure_level(item: &Item) -> usize {
    item.level.saturating_sub(1) as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Caret, Range};
    use renderfi::{NodeId, TableInfo};

    fn id(n: u64) -> AccessId {
        AccessId::node(NodeId(n))
    }

    fn item(n: u64, parent: Option<u64>, role: &str, children: &[u64]) -> Item {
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

    #[test]
    fn roles() {
        let mut b = item(1, None, "button", &[]);
        assert_eq!(role(&b), ("AXButton", None));
        b.expanded = Some(false);
        assert_eq!(role(&b), ("AXDisclosureTriangle", None));
        assert_eq!(role(&item(1, None, "switch", &[])), ("AXCheckBox", Some("AXSwitch")));
        assert_eq!(role(&item(1, None, "tab", &[])), ("AXRadioButton", Some("AXTabButton")));
        assert_eq!(role(&item(1, None, "treeitem", &[])), ("AXRow", Some("AXOutlineRow")));
        assert_eq!(role(&item(1, None, "searchbox", &[])), ("AXTextField", Some("AXSearchField")));
        assert_eq!(role(&item(1, None, "status", &[])), ("AXGroup", Some("AXApplicationStatus")));
        assert_eq!(role(&item(1, None, "alert", &[])), ("AXGroup", Some("AXApplicationAlert")));
        assert_eq!(role(&item(1, None, "dialog", &[])), ("AXGroup", Some("AXApplicationDialog")));
        assert_eq!(role(&item(1, None, "something-new", &[])), ("AXGroup", None));
        let mut t = item(1, None, "textbox", &[]);
        assert_eq!(role(&t).0, "AXTextField");
        t.multiline = true;
        assert_eq!(role(&t).0, "AXTextArea");
        assert_eq!(role(&item(1, None, "terminal", &[])).0, "AXTextArea");
        let mut c = item(1, None, "combobox", &[]);
        assert_eq!(role(&c).0, "AXPopUpButton");
        c.actions = vec!["edit"];
        assert_eq!(role(&c).0, "AXComboBox");
        assert_eq!(role_words(&item(1, None, "heading", &[])), "heading");
        assert_eq!(role_words(&item(1, None, "button", &[])), "");
    }

    #[test]
    fn names_and_values() {
        let mut t = item(1, None, "text", &[]);
        t.name = "Hello".into();
        assert_eq!(name_as(&t), NameAs::Value);
        assert_eq!(value(&t), Some(Val::Text("Hello")));
        assert_eq!(name_as(&item(1, None, "heading", &[])), NameAs::Title);
        assert_eq!(name_as(&item(1, None, "button", &[])), NameAs::Label);

        let mut c = item(1, None, "checkbox", &[]);
        assert_eq!(value(&c), Some(Val::Number(0.0)));
        c.checked = Some(true);
        assert_eq!(value(&c), Some(Val::Number(1.0)));

        let mut f = item(1, None, "textbox", &[]);
        assert_eq!(value(&f), Some(Val::Text("")));
        f.value = Some("abc".into());
        assert_eq!(value(&f), Some(Val::Text("abc")));

        let mut s = item(1, None, "slider", &[]);
        s.value = Some("35 %".into());
        s.range = Some(Range { value: 0.35, min: 0.0, max: 1.0, step: 0.0 });
        assert_eq!(value(&s), Some(Val::Number(0.35)));
        assert_eq!(limits(&s), Some((0.0, 1.0)));
        s.range = Some(Range { value: 3.0, min: f64::MIN, max: f64::MAX, step: 0.0 });
        assert_eq!(limits(&s), None);

        assert_eq!(value(&item(1, None, "group", &[])), None);
    }

    #[test]
    fn actions_make_requests() {
        let mut b = item(1, None, "button", &[]);
        assert_eq!(action(&b, Act::Press), None);
        b.actions = vec!["click"];
        assert_eq!(action(&b, Act::Press), Some(Request::Click(id(1))));
        assert_eq!(action(&b, Act::Increment), None);
        b.disabled = true;
        assert_eq!(action(&b, Act::Press), None);

        let s = item(2, None, "slider", &[]);
        assert_eq!(action(&s, Act::Increment), Some(Request::Step(id(2), true)));
        assert_eq!(action(&s, Act::Decrement), Some(Request::Step(id(2), false)));

        let mut bar = item(3, None, "scrollbar", &[]);
        bar.range = Some(Range { value: 95.0, min: 0.0, max: 100.0, step: 0.0 });
        assert_eq!(action(&bar, Act::Increment), Some(Request::SetValue(id(3), 100.0)));
        assert_eq!(action(&bar, Act::Decrement), Some(Request::SetValue(id(3), 85.0)));

        let mut combo = item(4, None, "combobox", &[]);
        combo.expanded = Some(false);
        assert_eq!(action(&combo, Act::ShowMenu), Some(Request::Expand(id(4), true)));
        assert_eq!(action(&combo, Act::Cancel), None);
        combo.expanded = Some(true);
        assert_eq!(action(&combo, Act::Cancel), Some(Request::Expand(id(4), false)));
        // without a click, pressing opens or closes
        assert_eq!(action(&combo, Act::Press), Some(Request::Expand(id(4), false)));

        // a tree row opens with "disclosed", not with the menu action
        let mut row = item(5, None, "treeitem", &[]);
        row.expanded = Some(false);
        assert_eq!(action(&row, Act::ShowMenu), None);
        assert_eq!(set_expanded(&row, true), Some(Request::Expand(id(5), true)));

        // a native widget's part keeps its own names
        let mut part = item(6, None, "button", &[]);
        part.id.part = 7;
        part.actions = vec!["select", "increment"];
        assert_eq!(action(&part, Act::Press), Some(Request::Part(part.id, "select")));
        assert_eq!(action(&part, Act::Increment), Some(Request::Part(part.id, "increment")));
    }

    #[test]
    fn setters_make_requests() {
        let mut f = item(1, None, "textbox", &[]);
        assert_eq!(set_value(&f, Val::Text("hi")), Some(Request::SetText(id(1), "hi".into())));
        assert_eq!(set_value(&f, Val::Number(2.0)), None);
        assert!(value_settable(&f));
        assert_eq!(set_text_selection(&f, 4, 2), Some(Request::Select(id(1), 2, 4)));
        assert_eq!(set_focused(&f), Some(Request::Focus(id(1))));
        f.disabled = true;
        assert_eq!(set_value(&f, Val::Text("hi")), None);
        assert!(!value_settable(&f));

        let mut s = item(2, None, "slider", &[]);
        s.range = Some(Range { value: 0.5, min: 0.0, max: 1.0, step: 0.1 });
        assert_eq!(set_value(&s, Val::Number(7.0)), Some(Request::SetValue(id(2), 1.0)));
        let mut p = item(3, None, "progressbar", &[]);
        p.range = s.range;
        assert_eq!(set_value(&p, Val::Number(0.2)), None);

        assert_eq!(set_focused(&item(4, None, "group", &[])), None);

        let mut opt = item(5, None, "option", &[]);
        opt.actions = vec!["click"];
        assert_eq!(set_selected(&opt, true), Some(Request::Click(id(5))));
        assert_eq!(set_selected(&opt, false), None);
        opt.selected = true;
        assert_eq!(set_selected(&opt, true), None);
    }

    #[test]
    fn notes_for_changes() {
        let mut list = item(1, None, "listbox", &[2, 3]);
        list.name = "L".into();
        let mut a = item(2, Some(1), "option", &[]);
        let b = item(3, Some(1), "option", &[]);
        let mut cb = item(4, None, "checkbox", &[]);
        let old = snap(vec![list.clone(), a.clone(), b.clone(), cb.clone()]);
        a.selected = true;
        cb.checked = Some(true);
        list.children.push(id(9));
        let new = Snapshot::from_items(vec![list, a, b, item(9, Some(1), "option", &[]), cb], Some(id(4)), None);
        let changes = crate::diff(&old, &new);
        let got = notes(&old, &new, &changes);
        assert!(got.contains(&Note::LayoutChanged(Some(id(1)))));
        assert!(got.contains(&Note::Created(id(9))));
        assert!(got.contains(&Note::SelectedChildrenChanged(id(1))));
        assert!(got.contains(&Note::ValueChanged(id(4))));
        assert!(got.contains(&Note::FocusedUIElementChanged(id(4))));
        assert!(!got.contains(&Note::SelectedRowsChanged(id(1))));
        // each once
        let mut seen = got.clone();
        seen.dedup();
        assert_eq!(seen.len(), got.len());
    }

    #[test]
    fn notes_for_rows_text_and_announcements() {
        let tree = item(1, None, "tree", &[2]);
        let mut row = item(2, Some(1), "treeitem", &[]);
        row.expanded = Some(false);
        let mut text = item(3, None, "text", &[]);
        text.name = "a".into();
        let old = snap(vec![tree.clone(), row.clone(), text.clone()]);
        row.expanded = Some(true);
        text.name = "b".into();
        let new = snap(vec![tree, row, text]);
        let changes = vec![
            Change::States(id(2)),
            Change::Name(id(3)),
            Change::Caret(id(3)),
            Change::TextSelection(id(3)),
            Change::Announce { id: id(3), text: "Saved".into(), live: Live::Assertive },
            Change::Children { parent: None, removed: vec![], added: vec![] },
        ];
        assert_eq!(
            notes(&old, &new, &changes),
            vec![
                Note::RowExpanded(id(2)),
                Note::ValueChanged(id(3)),
                Note::SelectedTextChanged(id(3)),
                Note::Announcement { text: "Saved".into(), high: true },
                Note::LayoutChanged(None),
            ]
        );
    }

    #[test]
    fn gone_elements() {
        let new = snap(vec![item(1, None, "group", &[2]), item(2, Some(1), "button", &[])]);
        // the root is the root element, never an element of its own
        assert_eq!(gone([id(1), id(2), id(3)].into_iter(), &new), vec![id(1), id(3)]);
    }

    #[test]
    fn screen_coordinates() {
        // the view's bottom left corner at (100, 200) on the screen, 400 x 300 points
        let view = (100.0, 200.0, 400.0, 300.0);
        assert_eq!(to_screen(Rect::new(10.0, 20.0, 30.0, 40.0), view), (110.0, 440.0, 30.0, 40.0));
        assert_eq!(to_screen(Rect::new(0.0, 0.0, 400.0, 300.0), view), (100.0, 200.0, 400.0, 300.0));
        assert_eq!(from_screen(110.0, 480.0, view), (10.0, 20.0));
        // a rectangle's top left corner comes back
        let (x, y, _, h) = to_screen(Rect::new(10.0, 20.0, 30.0, 40.0), view);
        assert_eq!(from_screen(x, y + h, view), (10.0, 20.0));
    }

    #[test]
    fn utf16_offsets() {
        let s = "aé😀b";
        assert_eq!(utf16_len(s), 5);
        assert_eq!(utf16_of(s, 2), 2);
        assert_eq!(utf16_of(s, 3), 4);
        assert_eq!(utf16_of(s, 9), 5);
        assert_eq!(char_of_utf16(s, 4), 3);
        // inside the surrogate pair: the end of the emoji
        assert_eq!(char_of_utf16(s, 3), 3);
        assert_eq!(char_of_utf16(s, 99), 4);
        assert_eq!(to_utf16_range(s, 2, 4), (2, 3));
        assert_eq!(to_utf16_range(s, 4, 2), (2, 3));
        assert_eq!(from_utf16_range(s, 2, 3), (2, 4));
        assert_eq!(from_utf16_range(s, 1, usize::MAX), (1, 4));
    }

    #[test]
    fn text_lines_and_caret() {
        let mut f = item(1, None, "textbox", &[]);
        f.value = Some("ab\ncd\n".into());
        let l = lines(&f);
        assert_eq!(l, vec![(0, 3), (3, 6), (6, 6)]);
        assert_eq!(line_of(&l, 0), 0);
        assert_eq!(line_of(&l, 2), 0);
        assert_eq!(line_of(&l, 4), 1);
        assert_eq!(line_of(&l, 6), 2);
        f.value = Some(String::new());
        assert_eq!(lines(&f), vec![(0, 0)]);

        let s = Snapshot::from_items(vec![f.clone()], None, Some(Caret { node: id(1), offset: 1, selection: (4, 1) }));
        assert_eq!(selection(&s, &f), Some((1, 4)));
        assert_eq!(caret(&s, &f), Some(1));
        let mut term = item(2, None, "terminal", &[]);
        term.caret = Some(5);
        assert_eq!(selection(&s, &term), Some((5, 5)));
        assert_eq!(selection(&s, &item(3, None, "textbox", &[])), None);
    }

    #[test]
    fn outline_rows() {
        let tree = item(1, None, "tree", &[2, 4]);
        let mut a = item(2, Some(1), "treeitem", &[3]);
        a.level = 1;
        let mut a1 = item(3, Some(2), "treeitem", &[]);
        a1.level = 2;
        let b = item(4, Some(1), "treeitem", &[]);
        let s = snap(vec![tree.clone(), a.clone(), a1.clone(), b.clone()]);
        assert_eq!(rows(&s, &tree), vec![id(2), id(3), id(4)]);
        assert_eq!(table_size(&s, &tree), Some((3, 1)));
        assert_eq!(row_index(&s, &a1), Some(1));
        assert_eq!(row_index(&s, &b), Some(2));
        assert_eq!(disclosure_level(&a1), 1);
        assert_eq!(disclosure_level(&b), 0);
    }

    #[test]
    fn table_rows_and_cells() {
        let table = item(1, None, "table", &[2, 5]);
        let r0 = item(2, Some(1), "row", &[3, 4]);
        let mut h0 = item(3, Some(2), "columnheader", &[]);
        h0.name = "Name".into();
        let h1 = item(4, Some(2), "columnheader", &[]);
        let r1 = item(5, Some(1), "row", &[6, 7]);
        let c0 = item(6, Some(5), "cell", &[]);
        let c1 = item(7, Some(5), "cell", &[]);
        let s = snap(vec![table.clone(), r0, h0.clone(), h1, r1.clone(), c0, c1.clone()]);
        assert_eq!(rows(&s, &table), vec![id(5)]);
        assert_eq!(table_size(&s, &table), Some((1, 2)));
        assert_eq!(row_index(&s, &r1), Some(0));
        assert_eq!(cell_place(&s, &c1), Some((0, 1)));
        assert_eq!(cell_place(&s, &h0), Some((0, 0)));
        assert_eq!(cell_at(&s, &table, 0, 1), Some(id(7)));
        assert_eq!(cell_place(&s, &table), None);
    }

    /// A password field is an AXTextField with the AXSecureTextField
    /// subrole (what password managers look for); its value is mask dots
    /// and VoiceOver can set it. A readonly field cannot be set.
    #[test]
    fn password_fields() {
        let mut pass = item(2, Some(1), "textbox", &[]);
        (pass.value, pass.actions, pass.protected) = (Some("\u{2022}\u{2022}".into()), vec!["edit"], true);
        assert_eq!(role(&pass), ("AXTextField", Some("AXSecureTextField")));
        assert_eq!(value(&pass), Some(Val::Text("\u{2022}\u{2022}")));
        assert!(value_settable(&pass));
        assert_eq!(set_value(&pass, Val::Text("s3cret")), Some(Request::SetText(id(2), "s3cret".into())));
        let mut user = item(3, Some(1), "textbox", &[]);
        user.actions = vec!["edit"];
        assert_eq!(role(&user), ("AXTextField", None));
        user.readonly = true;
        assert!(!value_settable(&user));
        assert_eq!(set_value(&user, Val::Text("x")), None);
    }
}
