//! The app lifecycle of docs/guide/app-lifecycle.md: hidden windows that
//! stop drawing, a save before the app quits, and window places and dock
//! layouts that come back on the next start.
//!
//!   cargo run --release -p renderfi --example guide_lifecycle
//!
//! `main` runs everything on the headless backend, with a saved state in
//! memory, and checks what happens.

#[path = "../tests/common/guide.rs"]
mod common;

use common::base_ui;
use rf_app::{AppWindow, SavedState};
use rf_platform as pf;
use rf_widgets::dock::Dock;

pub fn main() {
    let mut platform = pf::Platform::headless();
    let saved = SavedState::in_memory();
    // the system asks the app to quit after a few turns
    platform.inject(pf::Event::Lifecycle { window: pf::WindowId(1), change: pf::Lifecycle::Hidden });
    platform.inject(pf::Event::Lifecycle { window: pf::WindowId::APP, change: pf::Lifecycle::QuitRequested });
    let saved = run(&mut platform, saved).unwrap();
    assert!(saved.get("dock.main").is_some(), "the dock layout was kept");
    assert!(saved.window("main").is_some(), "the window place was kept");
    env_signals();
}

// region: env-markup
/// Markup that follows the window's life: `env.visible` (the web's
/// `document.visibilityState`), `env.focused` (`document.hasFocus()`)
/// and `env.online` (`navigator.onLine`).
const STATUS: &str = r#"<box class="app" style="flex-direction: column; gap: 6">
  <text class={env.online ? "" : "warning"}>{env.online ? "Online" : "Offline: changes wait"}</text>
  <text>{env.focused ? "Typing goes here" : "Click to type"}</text>
  <box class="spinner" style={env.visible ? "" : "animation-play-state: paused"}/>
</box>"#;
// endregion

fn env_signals() {
    let mut ui = base_ui();
    let root = ui.load_markup(STATUS).unwrap();
    ui.set_root(root).unwrap();
    ui.set_page_state(renderfi::PageState { visible: true, focused: true, online: false });
    ui.update(300.0, 100.0);
    assert!(ui.take_warnings().is_empty());
}

const MARKUP: &str = r#"<dock id="dock" class="app">
  <dock-split>
    <dock-area size="200"><dock-panel id="files" title="Files"/><dock-panel id="search" title="Search"/></dock-area>
    <dock-area><dock-panel id="editor" title="Editor"/></dock-area>
  </dock-split>
</dock>"#;

// region: lifecycle
/// A window whose place, size and dock layout come back on the next
/// start, that stops drawing while nobody can see it, and saves before
/// the app quits. `saved` is `SavedState::open("my-app")` in an app.
pub fn run(platform: &mut pf::Platform, mut saved: SavedState) -> Result<SavedState, pf::Error> {
    // write a moment after the last change, and at once on close or quit
    saved.set_autosave(Some(rf_app::saved::AUTOSAVE_DELAY));
    let mut ui = base_ui();
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).unwrap();
    let root = ui.load_markup(MARKUP).unwrap();
    ui.set_root(root).unwrap();
    let mut dock = Dock::attach(&mut ui, root).unwrap();
    if let Some(layout) = saved.dock("main") {
        let _ = dock.restore(&mut ui, layout); // a damaged layout changes nothing
    }
    // the size and place of the last run, checked against the screens there are now
    let mut desc = pf::WindowDesc { title: "Notes".into(), width: 800, height: 600, ..Default::default() };
    let placement = saved.restore_window("main", &mut desc, &platform.monitors());
    let mut win = AppWindow::open(platform, &desc, ui, None)?;
    if let Some(p) = &placement {
        SavedState::apply_window(p, &mut win.window); // maximized, fullscreen
    }
    let mut unsaved = false;
    loop {
        let timeout = [win.timeout(), saved.timeout()].into_iter().flatten().min();
        for event in platform.wait_events(timeout) {
            saved.observe("main", &win.window, platform, &event);
            match event {
                pf::Event::CloseRequested { .. } => return Ok(saved),
                pf::Event::Lifecycle { change: pf::Lifecycle::QuitRequested, .. } => {
                    // log out, shut down, Cmd+Q, the tab closes: save now
                    saved.set_dock("main", &dock.save(&win.ui));
                    let _ = saved.save();
                    return Ok(saved);
                }
                pf::Event::Lifecycle { change: pf::Lifecycle::LowMemory, .. } => {
                    // drop what can be made again
                }
                _ => {}
            }
            // hidden, frozen, online: the window and `env.*` follow by themselves
            for action in win.event(&event) {
                if dock.handle(&mut win.ui, &action) {
                    saved.set_dock("main", &dock.save(&win.ui));
                    continue;
                }
                unsaved = true; // an edit of the app
            }
        }
        // with unsaved work the system's quit is refused where it can be
        // (the web: the browser asks the user first, like `beforeunload`)
        platform.set_prevent_quit(unsaved);
        dock.frame(&mut win.ui);
        saved.tick(); // writes when the wait after the last change is over
        win.draw(); // a hidden window draws nothing and asks for no frames
    }
}
// endregion
