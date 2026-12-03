//! Cookbook recipes: dialogs, menus, tabs, drag and progress (docs/guide/cookbook.md).
//!
//!   cargo run --release -p renderfi --example guide_dialogs   # -> out/guide/*.png

#[path = "../tests/common/guide.rs"]
mod common;

use common::{Harness, base_ui};
use renderfi::{Action, Diagnostic, Input, Key, Modifiers, NodeId, PointerButton, Row, Ui, atoms};
use rf_widgets::Widgets;

pub fn main() {
    modal_dialog();
    toolbar_tooltips();
    tabs();
    context_menu();
    shortcuts();
    drag_reorder();
    progress();
}

// region: modal
const FILE_VIEW: &str = r##"
<box class="app">
  <style>
    .scrim { position: absolute; left: 0; top: 0; right: 0; bottom: 0; justify-content: center; align-items: center;
             background-color: #000000aa }
    .dialog { width: 300; box-shadow: 0 8 24 rgba(0, 0, 0, 0.5) }
    .btn.danger { background-color: var(--rf-danger); color: var(--rf-accent-fg) }
  </style>
  <text class="title">notes.txt</text>
  <box class="card grow"><text class="muted">The file is open.</text></box>
  <box class="row"><box class="grow"/><button id="delete" class="btn danger" on-click="file.delete"><text>Delete...</text></button></box>
</box>"##;

/// The dialog is made when it opens and destroyed when it closes, so a hidden
/// dialog costs nothing and cannot get input.
const CONFIRM: &str = r##"
<box id="scrim" class="scrim">
  <box id="dialog" class="card dialog" role="dialog" label="Delete file" on-dismiss="dialog.cancel">
    <text class="title">Delete notes.txt?</text>
    <text class="muted">This cannot be undone.</text>
    <box class="row">
      <box class="grow"/>
      <button id="cancel" class="btn" on-click="dialog.cancel"><text>Cancel</text></button>
      <button id="confirm" class="btn danger" on-click="dialog.confirm"><text>Delete</text></button>
    </box>
  </box>
</box>"##;

pub fn open_confirm(ui: &mut Ui) -> Result<NodeId, Vec<Diagnostic>> {
    let scrim = ui.load_markup(CONFIRM)?;
    let root = ui.context().root().expect("the app has a root");
    ui.append_child(root, scrim).unwrap(); // the last child paints on top
    let cancel = ui.find("cancel").unwrap();
    ui.focus(Some(cancel)); // Enter and Space press the focused button
    Ok(scrim)
}

/// Returns Some(true) when the user confirmed, Some(false) when they backed out.
pub fn modal_action(ui: &mut Ui, a: &Action) -> Option<bool> {
    let answer = match &*a.name {
        "file.delete" => {
            open_confirm(ui).unwrap();
            return None;
        }
        "dialog.confirm" => true,
        "dialog.cancel" => false, // the Cancel button, a press outside the dialog, or Escape
        _ => return None,
    };
    if let Some(scrim) = ui.find("scrim") {
        ui.destroy(scrim).unwrap();
    }
    Some(answer)
}
// endregion

fn modal_dialog() {
    let mut h = Harness::new(base_ui(), FILE_VIEW, (520.0, 260.0));
    for a in h.click("delete") {
        modal_action(&mut h.ui, &a);
    }
    h.frame();
    h.png("modal-dialog");
    // Escape closes it
    let answers: Vec<_> = h.press(Key::Escape, Modifiers::default()).iter().filter_map(|a| modal_action(&mut h.ui, a)).collect();
    assert_eq!(answers, [false]);
    assert!(h.ui.find("scrim").is_none());
    // and a click on Delete confirms
    for a in h.click("delete") {
        modal_action(&mut h.ui, &a);
    }
    h.frame();
    let answers: Vec<_> = h.click("confirm").iter().filter_map(|a| modal_action(&mut h.ui, a)).collect();
    assert_eq!(answers, [true]);
}

// region: toolbar
const TOOLBAR: &str = r##"
<box class="app">
  <style>
    .toolbar { height: 36; padding: 0 6; gap: 4; background-color: var(--rf-panel); border-radius: 6 }
    .tool { width: 28; height: 28; border-radius: 4; justify-content: center; align-items: center }
    .tool:hover { background-color: var(--rf-button-hover) }
    .tool > svg { width: 18; height: 18 }
    .sep { width: 1; height: 18; margin: 0 4; background-color: var(--rf-line) }
  </style>
  <box class="toolbar row">
    <button id="open" class="tool" on-click="file.open" tooltip="Open (Ctrl+O)" label="Open"><svg src="open"/></button>
    <button id="save" class="tool" on-click="file.save" tooltip="Save (Ctrl+S)" label="Save"><svg src="save"/></button>
    <box class="sep"/>
    <button id="undo" class="tool" on-click="edit.undo" tooltip="Undo (Ctrl+Z)" label="Undo"><svg src="undo"/></button>
  </box>
</box>"##;

/// Icons are SVG text. `currentColor` takes the node's `color`.
const ICONS: &[(&str, &str)] = &[
    ("open", r#"<path d="M3 6h6l2 2h10v11H3z"/>"#),
    ("save", r#"<path d="M5 3h11l3 3v15H5z M8 3v6h7V3 M8 21v-7h8v7"/>"#),
    ("undo", r#"<path d="M9 7 4 12l5 5 M4 12h9a5 5 0 0 1 0 10h-4"/>"#),
];

pub fn add_icons(ui: &mut Ui) {
    for (name, body) in ICONS {
        let svg = format!(
            r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"#
        );
        ui.add_svg(name, &svg).unwrap();
    }
}
// endregion

fn toolbar_tooltips() {
    let mut ui = base_ui();
    add_icons(&mut ui);
    let mut h = Harness::new(ui, TOOLBAR, (520.0, 120.0));
    // rest the pointer on a button: after TOOLTIP_DELAY the widgets show the tooltip
    let (x, y) = h.center("save");
    h.input(Input::PointerMove { x, y });
    h.advance(rf_widgets::TOOLTIP_DELAY + 0.1);
    h.advance(0.3); // the tooltip fades in
    h.png("toolbar-tooltip");
}

// region: tabs
const TABS: &str = r##"
<box class="app">
  <style>
    .hidden { display: none }
    .tabs { gap: 2 }
    .tab { height: 28; padding: 0 14; border-radius: 6; align-items: center; color: var(--rf-muted); cursor: pointer }
    .tab:hover { color: var(--rf-fg) }
    .tab.active { background-color: var(--rf-panel); color: var(--rf-fg); font-weight: bold }
    .page { flex-direction: column; gap: 8 }
  </style>
  <box class="tabs row" role="tablist">
    <box id="tab-general" class="tab active" role="tab" on-click="tab:general"><text>General</text></box>
    <box id="tab-editor" class="tab" role="tab" on-click="tab:editor"><text>Editor</text></box>
    <box id="tab-keys" class="tab" role="tab" on-click="tab:keys"><text>Keys</text></box>
  </box>
  <box class="card grow">
    <box id="page-general" class="page" role="tabpanel"><text class="title">General</text><checkbox checked>Check for updates</checkbox></box>
    <box id="page-editor" class="page hidden" role="tabpanel"><text class="title">Editor</text><toggle>Word wrap</toggle></box>
    <box id="page-keys" class="page hidden" role="tabpanel"><text class="title">Keys</text><text class="muted">Ctrl+S saves.</text></box>
  </box>
</box>"##;

const TAB_NAMES: [&str; 3] = ["general", "editor", "keys"];

/// Show one page and mark its tab. Hidden pages (display: none) cost no layout.
pub fn show_tab(ui: &mut Ui, name: &str) {
    for tab in TAB_NAMES {
        let (button, page) = (ui.find(&format!("tab-{tab}")).unwrap(), ui.find(&format!("page-{tab}")).unwrap());
        ui.set_class(button, "active", tab == name).unwrap();
        ui.set_class(page, "hidden", tab != name).unwrap();
    }
}

pub fn tabs_action(ui: &mut Ui, a: &Action) {
    if let Some(name) = a.name.strip_prefix("tab:") {
        show_tab(ui, name);
    }
}
// endregion

fn tabs() {
    let mut h = Harness::new(base_ui(), TABS, (520.0, 200.0));
    for a in h.click("tab-editor") {
        tabs_action(&mut h.ui, &a);
    }
    h.frame();
    let page = h.ui.find("page-editor").unwrap();
    assert!(h.ui.layout(page).is_some_and(|l| l.rect.height > 0.0));
    h.png("tabs");
}

// region: context-menu
const CANVAS: &str = r##"
<box class="app">
  <style> .area { justify-content: center; align-items: center; border-radius: 8; border-width: 1; border-color: var(--rf-line); background-color: var(--rf-panel) } </style>
  <box id="area" class="area grow" on-press="area.press"><text class="muted">Right-click here</text></box>
  <context-menu id="area-menu">
    <menu-item on-click="edit.copy" shortcut="Ctrl+C">Copy</menu-item>
    <menu-item on-click="edit.paste" shortcut="Ctrl+V">Paste</menu-item>
    <menu-separator/>
    <menu-item on-click="edit.delete" shortcut="Delete">Delete</menu-item>
  </context-menu>
</box>"##;

/// Open the menu at the pointer when the area gets a right-click (button 1).
/// The chosen menu item comes back from `Widgets::input` as a normal "click" action.
pub fn context_action(ui: &mut Ui, widgets: &mut Widgets, a: &Action) {
    if &*a.name == "area.press" && a.button == PointerButton::Secondary {
        let menu = ui.find("area-menu").unwrap();
        widgets.open_context_menu(ui, menu, a.x, a.y).unwrap();
    }
}
// endregion

fn context_menu() {
    let mut h = Harness::new(base_ui(), CANVAS, (520.0, 260.0));
    let at = (200.0, 80.0);
    for a in h.click_at(at, PointerButton::Secondary) {
        context_action(&mut h.ui, &mut h.widgets, &a);
    }
    h.frame();
    assert!(h.widgets.popup_open());
    h.advance(1.0);
    h.png("context-menu");
    // the first item
    let popup = h.widgets.popup_node().unwrap();
    let item = h.ui.context().node(popup).unwrap().children[0];
    let to = h.center_of(item);
    let chosen: Vec<String> = h.click_at(to, PointerButton::Primary).iter().map(|a| a.name.to_string()).collect();
    assert_eq!(chosen, ["edit.copy"]);
}

// region: shortcuts
const EDITOR: &str = r##"
<box class="app">
  <menu-bar>
    <menu id="file-menu" title="File">
      <menu-item on-click="file.new" shortcut="Ctrl+N">New</menu-item>
      <menu-item on-click="file.save" shortcut="Ctrl+S">Save</menu-item>
      <menu-separator/>
      <menu-item on-click="file.quit" shortcut="Ctrl+Q">Quit</menu-item>
    </menu>
    <menu title="Edit">
      <menu-item on-click="edit.undo" shortcut="Ctrl+Z">Undo</menu-item>
      <menu-item on-click="edit.redo" shortcut="Shift+Ctrl+Z, Ctrl+Y">Redo</menu-item>
    </menu>
  </menu-bar>
  <box class="card grow"><text id="log" class="muted">Press Ctrl+S</text></box>
</box>"##;

/// There is no key map in the app: the shortcut text on a menu item is the
/// key map. `Widgets::input` turns the key into the item's own action, so a
/// click and its shortcut take the same path.
pub fn editor_action(ui: &mut Ui, a: &Action) {
    let log = ui.find("log").unwrap();
    ui.set(log, atoms::TEXT, format!("{} ({})", a.name, a.event)).unwrap();
}
// endregion

fn shortcuts() {
    let mut h = Harness::new(base_ui(), EDITOR, (520.0, 160.0));
    let ctrl = Modifiers { ctrl: true, ..Default::default() };
    let actions = h.press(Key::Char('s'), ctrl);
    assert_eq!(actions.iter().map(|a| &*a.name).collect::<Vec<_>>(), ["file.save"]);
    for a in &actions {
        editor_action(&mut h.ui, a);
    }
    // the menu shows the shortcut too
    h.click("file-menu");
    h.advance(1.0);
    h.png("shortcuts-menu");
}

// region: drag-reorder
const TASKS: &str = r##"
<box class="app">
  <style>
    .task { height: 30; padding: 0 10; gap: 8; flex-direction: row; align-items: center; border-radius: 4; border-width: 1;
            border-color: var(--rf-line); background-color: var(--rf-panel); cursor: grab }
    .task.dragging { opacity: 0.5; cursor: grabbing }
    .task.over { border-color: var(--rf-accent) }
    .grip { color: var(--rf-muted) }
  </style>
  <text class="title">Tasks</text>
  <repeat each={tasks} style="flex-direction: column; gap: 4">
    <box class="task" on-drag={item.drag}><text class="grip">::</text><text text={item.title}/></box>
  </repeat>
</box>"##;

/// The order lives in the app. The repeat shows it.
pub struct Tasks {
    pub order: Vec<String>,
}

pub fn show_tasks(ui: &mut Ui, tasks: &Tasks) {
    let rows = tasks.order.iter().map(|t| Row::new(t.replace(' ', "_")).with("title", t.as_str()).with("drag", format!("drag:{t}"))).collect();
    ui.set_list("tasks", rows);
}

/// The index of the row under the pointer.
fn row_at(ui: &Ui, y: f32) -> usize {
    let rows = ui.find_by_class("task");
    rows.iter().position(|&r| ui.layout(r).is_some_and(|l| y < l.rect.y + l.rect.height / 2.0)).unwrap_or(rows.len().saturating_sub(1))
}

pub fn tasks_action(ui: &mut Ui, tasks: &mut Tasks, a: &Action) {
    let Some(title) = a.name.strip_prefix("drag:") else { return };
    let rows = ui.find_by_class("task");
    match a.event {
        "drag-start" => ui.add_class(a.node, "dragging").unwrap(),
        "drag" => {
            // show where it would land
            for (i, &r) in rows.iter().enumerate() {
                ui.set_class(r, "over", i == row_at(ui, a.y)).unwrap();
            }
        }
        "drag-end" | "drag-cancel" => {
            for &r in &rows {
                ui.remove_class(r, "dragging").unwrap();
                ui.remove_class(r, "over").unwrap();
            }
            if a.event == "drag-end" {
                let to = row_at(ui, a.y);
                let from = tasks.order.iter().position(|t| t == title).unwrap();
                let item = tasks.order.remove(from);
                tasks.order.insert(to, item);
                show_tasks(ui, tasks); // the rows move; none is rebuilt
            }
        }
        _ => {}
    }
}
// endregion

fn drag_reorder() {
    let mut h = Harness::new(base_ui(), TASKS, (520.0, 220.0));
    let mut tasks = Tasks { order: ["Write docs", "Fix bug", "Ship it"].map(String::from).to_vec() };
    show_tasks(&mut h.ui, &tasks);
    h.frame();
    let rows = h.ui.find_by_class("task");
    let (from, to) = (h.center_of(rows[0]), (h.center_of(rows[2]).0, h.center_of(rows[2]).1 + 10.0));
    // stop half way to take a picture of the drag in progress
    let mid = (from.0, (from.1 + to.1) / 2.0 + 14.0);
    let actions = h.input(Input::PointerMove { x: from.0, y: from.1 });
    assert!(actions.is_empty());
    h.input(Input::PointerDown { x: from.0, y: from.1, button: PointerButton::Primary, mods: Modifiers::default() });
    for step in [(from.0, from.1 + 10.0), mid] {
        for a in h.input(Input::PointerMove { x: step.0, y: step.1 }) {
            tasks_action(&mut h.ui, &mut tasks, &a);
        }
    }
    h.png("drag-reorder");
    for a in h.input(Input::PointerMove { x: to.0, y: to.1 }) {
        tasks_action(&mut h.ui, &mut tasks, &a);
    }
    for a in h.input(Input::PointerUp { x: to.0, y: to.1, button: PointerButton::Primary }) {
        tasks_action(&mut h.ui, &mut tasks, &a);
    }
    h.frame();
    assert_eq!(tasks.order, ["Fix bug", "Ship it", "Write docs"]);
}

// region: progress
const PROGRESS: &str = r##"
<box class="app">
  <style>
    .bar { height: 8; border-radius: 4; background-color: var(--rf-field); overflow: hidden }
    .fill { height: 8; border-radius: 4; background-color: var(--rf-accent); transition: width 250ms ease-out }
    .busy { width: 30%; position: absolute; top: 0; left: 0; animation: slide 1.2s ease-in-out infinite alternate }
    @keyframes slide { from { left: 0% } to { left: 70% } }
    .statusbar { height: 24; padding: 0 10; gap: 12; border-radius: 4; background-color: var(--rf-header); color: var(--rf-muted) }
  </style>
  <box class="card">
    <box class="row"><text class="grow" text={job.name}/><text class="muted" text={job.percent}/></box>
    <box class="bar"><box class="fill" width={job.width}/></box>
    <text class="muted">Waiting for the server...</text>
    <box class="bar"><box class="fill busy"/></box>
  </box>
  <box class="grow"/>
  <box class="statusbar row"><text text={status.left}/><box class="grow"/><text text={status.right}/></box>
</box>"##;

/// Call it whenever the progress changes. Only the bound properties change:
/// no markup is built and no node is created.
pub fn show_progress(ui: &mut Ui, name: &str, done: u32, total: u32) {
    let percent = 100.0 * done as f32 / total.max(1) as f32;
    ui.set_data("job.name", name);
    ui.set_data("job.percent", format!("{percent:.0}%"));
    ui.set_data("job.width", format!("{percent}%")); // a string like "40%" is a valid width
    ui.set_data("status.left", format!("{done} of {total} files"));
}
// endregion

fn progress() {
    let mut h = Harness::new(base_ui(), PROGRESS, (520.0, 220.0));
    h.ui.set_data("status.right", "Connected");
    show_progress(&mut h.ui, "Copying photos", 0, 8);
    h.frame();
    show_progress(&mut h.ui, "Copying photos", 3, 8);
    h.frame(); // a transition starts at the first frame that sees the change
    h.advance(0.3); // it finishes, the busy bar moves on
    assert!(h.ui.is_animating());
    h.png("progress");
}
