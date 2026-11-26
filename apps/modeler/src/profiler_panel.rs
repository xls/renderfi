//! The profiler (rf-profiler) in the modeler, in its three places:
//!
//! - View > Profiler over the Window: over the lower part of the window.
//! - View > Profiler Panel: a dock panel, a tab beside the timeline.
//! - View > Profiler in its Own Window: a window of its own
//!   (`rf_app::ProfilerHost` makes it).
//!
//! Choosing a place moves the viewer there and keeps what it shows;
//! choosing the place it is in hides it. View > Show or Hide the Profiler
//! (Ctrl+Shift+P) shows and hides it where it is. The toolbar's Detach
//! and Attach buttons move it into its own window and back.

use renderfi::{Action, Error, Ui};
use rf_profiler::{Mode, Profiler};
use rf_widgets::check;
use rf_widgets::dock::{Dock, Zone};

/// The panel's id: its name in saved layouts.
pub const PANEL: &str = "profiler";

/// Open or close the profiler's panel. Returns true when it is open now.
/// An open viewer moves into the panel and keeps what it shows.
pub fn toggle(ui: &mut Ui, dock: &mut Dock, profiler: &mut Profiler) -> Result<bool, Error> {
    if dock.find_panel(ui, PANEL).is_some() {
        profiler.unmount(ui);
        remove(ui, dock)?;
        return Ok(false);
    }
    let panel = ui.load_markup(r#"<dock-panel id="profiler" title="Profiler" title-key="panel.profiler"/>"#).map_err(|_| Error::InvalidArgument("the profiler panel does not load"))?;
    let beside = dock.find_panel(ui, "animator").and_then(|p| dock.area_of(ui, p)).or_else(|| dock.areas(ui).first().copied());
    let area = beside.ok_or(Error::InvalidArgument("the dock has no area"))?;
    dock.move_panel(ui, panel, area, Zone::Center)?;
    profiler.mount(ui, panel)?;
    Ok(true)
}

/// Show the viewer over the window or in its own window, from wherever it
/// is (a panel goes away), or hide it when it is already there.
pub fn show_in(ui: &mut Ui, dock: &mut Dock, profiler: &mut Profiler, mode: Mode) -> Result<(), Error> {
    if profiler.is_open() && profiler.mode() == mode {
        profiler.close(ui);
        return Ok(());
    }
    // out of the panel first, so that the viewer stays open
    profiler.set_mode(ui, mode)?;
    remove(ui, dock)?;
    profiler.open(ui)
}

/// The panel goes (its viewer was moved out or closed before).
fn remove(ui: &mut Ui, dock: &mut Dock) -> Result<(), Error> {
    if let Some(panel) = dock.find_panel(ui, PANEL) {
        dock.remove_panel(ui, panel)?;
        ui.destroy(panel)?;
    }
    Ok(())
}

/// The profiler's actions: the View menu, and the docked viewer's own
/// buttons. True when it was one.
pub fn action(ui: &mut Ui, dock: &mut Dock, profiler: &mut Profiler, a: &Action) -> bool {
    let done = match (&*a.name, a.event) {
        ("profiler.panel", "click") => toggle(ui, dock, profiler).map(drop),
        ("profiler.overlay", "click") => show_in(ui, dock, profiler, Mode::Overlay),
        ("profiler.window", "click") => show_in(ui, dock, profiler, Mode::Window),
        // where it is; a hidden panel goes (see `frame`)
        ("profiler.toggle", "click") => profiler.toggle(ui),
        _ => return profiler.handle(ui, a),
    };
    if let Err(e) = done {
        eprintln!("profiler: {e}");
    }
    true
}

/// Once per loop turn, after the profiler's frame: Attach back into the
/// panel (the viewer asks for it), a panel whose viewer was hidden
/// (Ctrl+Shift+P) goes, and the menu's check marks follow the viewer.
pub fn frame(ui: &mut Ui, dock: &mut Dock, profiler: &mut Profiler) {
    if profiler.take_request() == Some(Mode::Panel) && !profiler.is_docked() {
        let _ = toggle(ui, dock, profiler);
    }
    if profiler.is_docked() && !profiler.is_open() {
        let _ = toggle(ui, dock, profiler);
    }
    let open = profiler.is_open();
    for (id, mode) in [("profiler-overlay", Mode::Overlay), ("profiler-panel", Mode::Panel), ("profiler-window", Mode::Window)] {
        let on = open && profiler.mode() == mode;
        if let Some(item) = ui.find(id)
            && check::checked(ui, item) != on
        {
            let _ = check::set_checked(ui, item, on);
        }
    }
}
