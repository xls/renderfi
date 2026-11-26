//! The View menu puts the profiler over the window, into a dock panel (a
//! tab beside the timeline) or into its own window; the viewer keeps what
//! it shows on the way. Choosing its place again hides it.

#[path = "../../../crates/renderfi/tests/common/modeler.rs"]
mod modeler;
#[allow(dead_code)]
#[path = "../src/tool_panel.rs"]
mod tool_panel;

use renderfi::{Action, Input, Key, Modifiers, Ui};
use rf_profiler::{Mode, Options, Profiler};
use rf_widgets::check;
use rf_widgets::dock::Dock;

const W: f32 = 1400.0;
const H: f32 = 900.0;

fn menu(name: &str) -> Action {
    Action { name: name.into(), event: "click", ..Action::default() }
}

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
    assert!(tool_panel::PROFILER.toggle(&mut ui, &mut dock, &mut profiler).unwrap());
    assert!(profiler.is_open() && profiler.is_docked() && profiler.ui().is_none());
    let panel = dock.find_panel(&ui, tool_panel::PROFILER.id).expect("the panel");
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

    // again: the panel goes, and the overlay opens on the shortcut
    assert!(!tool_panel::PROFILER.toggle(&mut ui, &mut dock, &mut profiler).unwrap());
    assert!(dock.find_panel(&ui, tool_panel::PROFILER.id).is_none());
    assert!(!profiler.is_open() && !profiler.is_docked());
    assert!(profiler.event(&mut ui, &hotkey));
    assert!(profiler.is_open() && profiler.ui().is_some());
    profiler.close(&mut ui);

    // a new layout that drops the panel: the profiler notices
    tool_panel::PROFILER.toggle(&mut ui, &mut dock, &mut profiler).unwrap();
    let panel = dock.find_panel(&ui, tool_panel::PROFILER.id).unwrap();
    dock.remove_panel(&mut ui, panel).unwrap();
    ui.destroy(panel).unwrap();
    profiler.frame(&mut ui);
    assert!(!profiler.is_open() && !profiler.is_docked());
    rf_trace::set_enabled(false);
}

#[test]
fn the_view_menu_moves_the_profiler_between_its_three_places() {
    let mut ui = Ui::with_threads(1);
    let mut m = modeler::open(&mut ui, "dark", "en");
    let node = modeler::dock_node(&ui);
    let mut dock = Dock::attach(&mut ui, node).unwrap();
    let mut profiler = Profiler::with_options(&mut ui, Options { background: false, open_at_start: false, ..Options::default() }).unwrap();
    let mut turn = |ui: &mut Ui, dock: &mut Dock, profiler: &mut Profiler| {
        profiler.frame(ui);
        tool_panel::PROFILER.frame(ui, dock, profiler);
        dock.frame(ui);
        m.frame(ui, W, H);
    };
    let checked = |ui: &Ui| ["profiler-overlay", "profiler-panel", "profiler-window"].map(|id| check::checked(ui, ui.find(id).unwrap()));
    let mut capture = rf_trace::Capture::new();
    capture.push_frame(1_000, 2_000);
    let act = |ui: &mut Ui, dock: &mut Dock, profiler: &mut Profiler, name: &str| assert!(tool_panel::PROFILER.action(ui, dock, profiler, &menu(name)));

    act(&mut ui, &mut dock, &mut profiler, "profiler.overlay");
    profiler.load_capture(capture.clone());
    turn(&mut ui, &mut dock, &mut profiler);
    assert!(profiler.is_open() && profiler.mode() == Mode::Overlay);
    assert_eq!(checked(&ui), [true, false, false]);

    // over the window -> its own window -> the panel -> its own window
    act(&mut ui, &mut dock, &mut profiler, "profiler.window");
    turn(&mut ui, &mut dock, &mut profiler);
    assert!(profiler.is_open() && profiler.mode() == Mode::Window);
    assert_eq!(checked(&ui), [false, false, true]);
    act(&mut ui, &mut dock, &mut profiler, "profiler.panel");
    turn(&mut ui, &mut dock, &mut profiler);
    assert!(profiler.is_open() && profiler.is_docked() && dock.find_panel(&ui, tool_panel::PROFILER.id).is_some());
    assert_eq!(checked(&ui), [false, true, false]);
    act(&mut ui, &mut dock, &mut profiler, "profiler.window");
    turn(&mut ui, &mut dock, &mut profiler);
    assert!(profiler.is_open() && profiler.mode() == Mode::Window);
    assert!(dock.find_panel(&ui, tool_panel::PROFILER.id).is_none(), "the panel went");
    assert_eq!(profiler.capture(), capture, "the capture came along all the way");
    assert!(profiler.is_paused());

    // Attach puts it back into the panel it came from
    assert!(profiler.handle(&mut ui, &menu("rf-profiler:detach")));
    turn(&mut ui, &mut dock, &mut profiler);
    assert!(profiler.is_open() && profiler.is_docked() && dock.find_panel(&ui, tool_panel::PROFILER.id).is_some());
    assert_eq!(profiler.capture(), capture);

    // the shortcut hides it where it is: the panel goes
    let hotkey = Input::Key { key: Key::Char('P'), pressed: true, mods: Modifiers { ctrl: true, shift: true, ..Modifiers::default() } };
    assert!(profiler.event(&mut ui, &hotkey));
    turn(&mut ui, &mut dock, &mut profiler);
    assert!(!profiler.is_open() && !profiler.is_docked() && dock.find_panel(&ui, tool_panel::PROFILER.id).is_none());
    assert_eq!(checked(&ui), [false, false, false]);

    // choosing the place it is in hides it
    act(&mut ui, &mut dock, &mut profiler, "profiler.window");
    act(&mut ui, &mut dock, &mut profiler, "profiler.window");
    assert!(!profiler.is_open());
    act(&mut ui, &mut dock, &mut profiler, "profiler.toggle");
    assert!(profiler.is_open() && profiler.mode() == Mode::Window, "Show or Hide opens it where it was");
    profiler.close(&mut ui);
    rf_trace::set_enabled(false);
}
