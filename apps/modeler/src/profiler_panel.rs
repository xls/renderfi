//! View > Profiler Panel: the profiler (rf-profiler) as a dock panel, a
//! tab beside the timeline. Choosing it again closes the panel, and the
//! viewer goes back to the window's overlay (View > Profiler over the
//! Window, Ctrl+Shift+P).

use renderfi::{Error, Ui};
use rf_profiler::Profiler;
use rf_widgets::dock::{Dock, Zone};

/// The panel's id: its name in saved layouts.
pub const PANEL: &str = "profiler";

/// Open or close the profiler's panel. Returns true when it is open now.
pub fn toggle(ui: &mut Ui, dock: &mut Dock, profiler: &mut Profiler) -> Result<bool, Error> {
    if let Some(panel) = dock.find_panel(ui, PANEL) {
        profiler.unmount(ui);
        dock.remove_panel(ui, panel)?;
        ui.destroy(panel)?;
        return Ok(false);
    }
    // only one view of the profiler: the overlay closes, the panel shows it
    profiler.close(ui);
    let panel = ui.load_markup(r#"<dock-panel id="profiler" title="Profiler" title-key="panel.profiler"/>"#).map_err(|_| Error::InvalidArgument("the profiler panel does not load"))?;
    let beside = dock.find_panel(ui, "animator").and_then(|p| dock.area_of(ui, p)).or_else(|| dock.areas(ui).first().copied());
    let area = beside.ok_or(Error::InvalidArgument("the dock has no area"))?;
    dock.move_panel(ui, panel, area, Zone::Center)?;
    profiler.mount(ui, panel)?;
    Ok(true)
}
