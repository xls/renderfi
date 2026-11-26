//! View > Profiler Panel docks the profiler as a tab beside the timeline;
//! choosing it again closes the panel and the overlay works again.

#[path = "../../../crates/renderfi/tests/common/modeler.rs"]
mod modeler;
#[path = "../src/profiler_panel.rs"]
mod profiler_panel;

use renderfi::{Input, Key, Modifiers, Ui};
use rf_profiler::{Options, Profiler};
use rf_widgets::dock::Dock;

const W: f32 = 1400.0;
const H: f32 = 900.0;

#[test]
fn the_profiler_docks_beside_the_timeline_and_back() {
    let mut ui = Ui::with_threads(1);
    let mut m = modeler::open(&mut ui, "dark", "en");
    let node = modeler::dock_node(&ui);
    let mut dock = Dock::attach(&mut ui, node).unwrap();
    let mut profiler = Profiler::with_options(&mut ui, Options { background: false, open_at_start: false, ..Options::default() }).unwrap();
    m.frame(&mut ui, W, H);
    // the overlay first
    let hotkey = Input::Key { key: Key::Char('p'), pressed: true, mods: Modifiers { ctrl: true, shift: true, ..Modifiers::default() } };
    assert!(profiler.event(&mut ui, &hotkey));
    assert!(profiler.is_open() && profiler.ui().is_some());

    // docked: a tab in the timeline's area, filled by the viewer
    assert!(profiler_panel::toggle(&mut ui, &mut dock, &mut profiler).unwrap());
    assert!(profiler.is_open() && profiler.is_docked() && profiler.ui().is_none());
    let panel = dock.find_panel(&ui, profiler_panel::PANEL).expect("the panel");
    let timeline = dock.find_panel(&ui, "animator").unwrap();
    assert_eq!(dock.area_of(&ui, panel), dock.area_of(&ui, timeline));
    for _ in 0..3 {
        profiler.frame(&mut ui);
        dock.frame(&mut ui);
        m.frame(&mut ui, W, H);
    }
    let (p, v) = (ui.layout(panel).unwrap().rect, ui.layout(profiler.node("window").unwrap()).unwrap().rect);
    assert!(p.width > 100.0 && (p.width, p.height) == (v.width, v.height), "{p:?} {v:?}");
    assert!(ui.take_warnings().is_empty());
    // docked, the shortcut is not the profiler's (the menu's Ctrl+Shift+P undocks)
    assert!(!profiler.event(&mut ui, &hotkey));

    // again: the panel goes, and the overlay opens on the shortcut
    assert!(!profiler_panel::toggle(&mut ui, &mut dock, &mut profiler).unwrap());
    assert!(dock.find_panel(&ui, profiler_panel::PANEL).is_none());
    assert!(!profiler.is_open() && !profiler.is_docked());
    assert!(profiler.event(&mut ui, &hotkey));
    assert!(profiler.is_open() && profiler.ui().is_some());
    profiler.close(&mut ui);

    // a new layout that drops the panel: the profiler notices
    profiler_panel::toggle(&mut ui, &mut dock, &mut profiler).unwrap();
    let panel = dock.find_panel(&ui, profiler_panel::PANEL).unwrap();
    dock.remove_panel(&mut ui, panel).unwrap();
    ui.destroy(panel).unwrap();
    profiler.frame(&mut ui);
    assert!(!profiler.is_open() && !profiler.is_docked());
}
