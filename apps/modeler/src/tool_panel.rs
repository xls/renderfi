//! The developer tools (the profiler and the inspector) in the modeler, in
//! their three places:
//!
//! - over the window (the profiler over the lower part, the inspector
//!   over the right side);
//! - a dock panel: the profiler a tab beside the timeline, the inspector
//!   a tab beside the properties;
//! - a window of its own (rf-app makes it).
//!
//! The tools are add-ins of the app's UI (`rf_app::tools::install`):
//! [`action`] and [`frame`] find them there.
//!
//! The profiler has the View menu: choosing a place moves the viewer
//! there and keeps what it shows; choosing the place it is in hides it;
//! View > Show or Hide the Profiler (Ctrl+Shift+P) shows and hides it
//! where it is. Both tools have Detach and Attach in their toolbars (into
//! the own window and back); the inspector's Dock button asks for its panel.

//!
//! The web build has no developer tools: [`action`] and [`frame`] do
//! nothing there, and [`remove_menu`] takes their menu items away.

use renderfi::{Action, Ui};
use rf_widgets::dock::Dock;
#[cfg(not(target_arch = "wasm32"))]
use {
    renderfi::Error,
    rf_app::rf_tool::{Mode, Tool},
    rf_app::tools::{with_inspector, with_profiler},
    rf_widgets::check,
    rf_widgets::dock::Zone,
};

/// The dock panel of one tool.
#[cfg(not(target_arch = "wasm32"))]
pub struct ToolPanel {
    /// The panel's id: its name in saved layouts, the start of the tool's
    /// menu actions (`profiler.panel`) and of its menu items' ids
    /// (`profiler-panel`).
    pub id: &'static str,
    title: &'static str,
    /// The panel it becomes a tab beside.
    beside: &'static str,
}

#[cfg(not(target_arch = "wasm32"))]
pub const PROFILER: ToolPanel = ToolPanel { id: "profiler", title: "Profiler", beside: "animator" };
#[cfg(not(target_arch = "wasm32"))]
pub const INSPECTOR: ToolPanel = ToolPanel { id: "inspector", title: "Inspector", beside: "properties" };

/// The tools' actions ([`ToolPanel::action`] of both tools in the UI).
#[cfg(not(target_arch = "wasm32"))]
pub fn action(ui: &mut Ui, dock: &mut Dock, a: &Action) -> bool {
    with_profiler(ui, |p, ui| PROFILER.action(ui, dock, &mut p.tool, a)) == Some(true) || with_inspector(ui, |i, ui| INSPECTOR.action(ui, dock, &mut i.tool.tool, a)) == Some(true)
}

/// Once per loop turn: [`ToolPanel::frame`] of both tools in the UI.
#[cfg(not(target_arch = "wasm32"))]
pub fn frame(ui: &mut Ui, dock: &mut Dock) {
    with_profiler(ui, |p, ui| PROFILER.frame(ui, dock, &mut p.tool));
    with_inspector(ui, |i, ui| INSPECTOR.frame(ui, dock, &mut i.tool.tool));
}

/// The web: no tools, so no action is theirs.
#[cfg(target_arch = "wasm32")]
pub fn action(_: &mut Ui, _: &mut Dock, _: &Action) -> bool {
    false
}

/// The web: no tools.
#[cfg(target_arch = "wasm32")]
pub fn frame(_: &mut Ui, _: &mut Dock) {}

/// Take the menu items of the developer tools away: for a build without
/// them, the web. They are the end of the View menu, from the separator
/// before "Show or Hide the Profiler" (three items before
/// `profiler-overlay`) to `edit-layout`.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub fn remove_menu(ui: &mut Ui) {
    let (Some(first), Some(last)) = (ui.find("profiler-overlay"), ui.find("edit-layout")) else { return };
    let tree = ui.context().tree();
    let Some(items) = tree.get(first).and_then(|n| n.parent).and_then(|menu| tree.get(menu)).map(|m| m.children.clone()) else { return };
    let (Some(from), Some(to)) = (items.iter().position(|&n| n == first), items.iter().position(|&n| n == last)) else { return };
    for &n in &items[from.saturating_sub(3)..=to] {
        let _ = ui.destroy(n);
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl ToolPanel {
    /// Open or close the tool's panel. Returns true when it is open now.
    /// An open tool moves into the panel and keeps what it shows.
    pub fn toggle(&self, ui: &mut Ui, dock: &mut Dock, tool: &mut dyn Tool) -> Result<bool, Error> {
        if dock.find_panel(ui, self.id).is_some() {
            tool.unmount(ui);
            self.remove(ui, dock)?;
            return Ok(false);
        }
        let markup = format!(r#"<dock-panel id="{0}" title="{1}" title-key="panel.{0}"/>"#, self.id, self.title);
        let panel = ui.load_markup(&markup).map_err(|_| Error::InvalidArgument("the tool's panel does not load"))?;
        let beside = dock.find_panel(ui, self.beside).and_then(|p| dock.area_of(ui, p)).or_else(|| dock.areas(ui).first().copied());
        let area = beside.ok_or(Error::InvalidArgument("the dock has no area"))?;
        dock.move_panel(ui, panel, area, Zone::Center)?;
        tool.mount(ui, panel)?;
        Ok(true)
    }

    /// Show the tool over the window or in its own window, from wherever
    /// it is (a panel goes away), or hide it when it is already there.
    pub fn show_in(&self, ui: &mut Ui, dock: &mut Dock, tool: &mut dyn Tool, mode: Mode) -> Result<(), Error> {
        if tool.is_open() && tool.mode() == mode {
            tool.close(ui);
            return Ok(());
        }
        // out of the panel first, so that the tool stays open
        tool.set_mode(ui, mode)?;
        self.remove(ui, dock)?;
        tool.open(ui)
    }

    /// The panel goes (its tool was moved out or closed before).
    fn remove(&self, ui: &mut Ui, dock: &mut Dock) -> Result<(), Error> {
        if let Some(panel) = dock.find_panel(ui, self.id) {
            dock.remove_panel(ui, panel)?;
            ui.destroy(panel)?;
        }
        Ok(())
    }

    /// The tool's actions: the View menu (`<id>.panel`, `<id>.overlay`,
    /// `<id>.window`, `<id>.toggle`), and the docked tool's own buttons.
    /// True when it was one.
    pub fn action(&self, ui: &mut Ui, dock: &mut Dock, tool: &mut dyn Tool, a: &Action) -> bool {
        let place = a.name.strip_prefix(self.id).and_then(|rest| rest.strip_prefix('.')).filter(|_| a.event == "click");
        let done = match place {
            Some("panel") => self.toggle(ui, dock, tool).map(drop),
            Some("overlay") => self.show_in(ui, dock, tool, Mode::Overlay),
            Some("window") => self.show_in(ui, dock, tool, Mode::Window),
            // where it is; a hidden panel goes (see `frame`)
            Some("toggle") if tool.is_open() => {
                tool.close(ui);
                Ok(())
            }
            Some("toggle") => tool.open(ui),
            _ => return tool.handle(ui, a),
        };
        if let Err(e) = done {
            eprintln!("{}: {e}", self.id);
        }
        true
    }

    /// Once per loop turn, after the tool's frame: the tool asks for its
    /// panel (Attach, Dock), a panel whose tool was hidden (its shortcut)
    /// or moved out (Detach) goes, and the menu's check marks follow.
    pub fn frame(&self, ui: &mut Ui, dock: &mut Dock, tool: &mut dyn Tool) {
        if !tool.is_docked() {
            let _ = self.remove(ui, dock);
        }
        if tool.take_request() == Some(Mode::Panel) && !tool.is_docked() {
            let _ = self.toggle(ui, dock, tool);
        }
        if tool.is_docked() && !tool.is_open() {
            let _ = self.toggle(ui, dock, tool);
        }
        let open = tool.is_open();
        for (place, mode) in [("overlay", Mode::Overlay), ("panel", Mode::Panel), ("window", Mode::Window)] {
            let on = open && tool.mode() == mode;
            if let Some(item) = ui.find(&format!("{}-{place}", self.id))
                && check::checked(ui, item) != on
            {
                let _ = check::set_checked(ui, item, on);
            }
        }
    }
}
