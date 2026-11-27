//! The markup modeler in a real window: hover, click, scroll, themes, languages.
//!
//!   cargo run --release -p modeler
//!
//! Keys: menu shortcuts (Ctrl+N/O/S/Q, Ctrl+Z, X in a view...) as shown in
//! the menus; Ctrl+Z, Ctrl+Shift+Z and Ctrl+Y undo and redo panel edits,
//! timeline key edits and outliner moves (Edit > Undo names the step,
//! see history.rs); T = switch theme, L = switch language, Esc = quit,
//! Ctrl+Space = maximize the panel under the pointer (again: back),
//! R = back to the first panel layout, Ctrl+Shift+P = show or hide the
//! profiler (frame times, a flame chart of every frame, counters) where it
//! is: over the window, a dock panel, or its own window (the View menu
//! and its Detach button move it; `RF_PROFILE=1` records from the start,
//! `RF_PROFILE=window` opens it in its own window).
//! The outliner is a tree-view: click, Ctrl/Shift+click and the arrow keys
//! select, F2 or a double-click renames, drag rows to move them, type to
//! jump to an item, right-click for its menu; it holds a "Big collection"
//! of 10,000 items. Click tools (or Tab to a toolbar and use the arrow
//! keys), buttons, views and keyframes.
//! The Properties panel is a property-grid on a schema (Transform,
//! Material, Modifiers): click the headers to open and close them, drag or
//! type numbers, Up/Down go from row to row, right-click a row to copy,
//! paste or reset its value.
//! Drag a tab to move its panel: onto an edge of an area to split it, onto
//! the middle to add a tab. Drag the bars between areas to resize them.
//! Drop files from a file manager on the outliner to add them as objects;
//! drag outliner rows out of the window to drop their names as text in
//! another app.
//! The widgets (rf-widgets): menus in the menu bar, a right-click menu in
//! the views, the Frame number field, the shading select and tooltips.
//! Chosen menu items and changed values are printed.
//! File > Open… and File > Save use the system's file dialogs (rf-services):
//! Save writes the panel layout to a file and shows a notification whose
//! "Show folder" button opens the folder; Open loads a saved layout.
//! View > Edit Layout (Ctrl+Shift+E) starts the layout editor: click an
//! element to select it, drag its handles, drag it to another place; the
//! inspector's panel has the palette, the properties and the diff with
//! Save (it writes examples/modeler when `RF_ASSETS_DIR` points there).
//! `RF_LAYOUT=<text>` starts with a saved panel layout; the layout is
//! printed at exit when `RF_VERBOSE` is set.
//! `RF_RECORD=<file>` writes the input as a script that a test can play
//! with `rf_testkit::TestApp::replay`.
//!
//! Rendering: Vulkan when available, else the CPU reference renderer
//! (fatmap). `RF_RENDERER=cpu` forces the CPU path. With Vulkan the four 3D
//! views are render targets the GPU draws (4x MSAA); on the CPU path
//! soft3d draws the same scenes (see views.rs).
//!
//! This file is the app. renderfi itself has no OS code: the app maps
//! rf-platform events to renderfi input and hands frames to a renderer.

#[path = "../../../crates/renderfi/tests/common/modeler.rs"]
mod modeler;
mod history;
#[cfg(test)]
mod tests;

// region: include-assets
// The files of examples/modeler, embedded by build.rs (rf-bundle): `static ASSETS`.
include!(concat!(env!("OUT_DIR"), "/assets.rs"));
// endregion
mod tool_panel;
mod views;

use renderfi::{Action, Input, NodeId, Ui, Value, atoms};
use rf_platform as pf;
use rf_app::{Renderer, cursor_icon, map_button, map_key, map_mods};
use rf_widgets::dock::Dock;
use rf_widgets::tree_view::TreeEvent;
use rf_timeline::{Timeline, TimelineView};
use rf_widgets::property_grid::PropertyEvent;
use rf_widgets::{Widgets, check, number, select};
use std::time::{Duration, Instant};

fn main() {
    let mut platform = match pf::Platform::new() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("cannot open a window: {e}");
            std::process::exit(1);
        }
    };
    let desc = pf::WindowDesc { title: "renderfi Modeler".into(), width: 1600, height: 1000, app_id: "renderfi.modeler".into(), ..Default::default() };
    let mut window = platform.create_window(&desc).expect("create window");
    // declared after the window, so it is dropped (and its surface freed) first
    let mut renderer = Renderer::new(&window);
    println!("window system: {:?}, renderer: {}", platform.backend(), renderer.name());
    // screen readers (Orca): off until one runs
    let mut access = rf_app::accessibility(&platform, &desc.title);

    let mut ui = Ui::new();
    // the system asks for less motion: scrolls jump instead of gliding
    ui.set_reduced_motion(platform.appearance().reduced_motion);
    // region: use-assets
    // examples/modeler is in the binary (build.rs); RF_ASSETS_DIR=examples/modeler
    // reads the files from disk instead and reloads CSS, languages and icons live
    rf_app::use_assets(&mut ui, &platform, renderfi::BundleAssets::new(ASSETS));
    // endregion
    // the widgets (menus, fields, popups, tooltips), and the timeline
    // panel (rf-timeline) with the animation it shows
    let modeler::Modeler { mut widgets, mut timeline, mut scene, .. } = modeler::open(&mut ui, "dark", "en");
    let mut app = App::new(&ui, &scene);
    // file dialogs and notifications (File > Open…, File > Save): nothing
    // runs until first used; answers wake the loop
    app.files = Some(Files::new(rf_app::services(&platform, rf_services::Options::new("renderfi.modeler", &desc.title)), rf_app::parent_window(&window)));
    // the dock moves and resizes the panels; it gets every action first
    let dock_node = modeler::dock_node(&ui);
    let mut dock = Dock::attach(&mut ui, dock_node).expect("dock");
    let first_layout = dock.save(&ui);
    if let Ok(layout) = std::env::var("RF_LAYOUT")
        && let Err(e) = dock.restore(&mut ui, &layout)
    {
        eprintln!("RF_LAYOUT: {e}");
    }

    // the profiler: Ctrl+Shift+P shows and hides it; the View menu puts it
    // over the window, into a dock panel or into its own window
    // (RF_PROFILE=window starts there); Save and Load use the file dialogs
    // the inspector: Ctrl+Shift+C picks an element, Ctrl+Shift+I shows and
    // hides it (in debug and editor mode: RF_MODE=debug, or a debug build);
    // `rf-inspect` and other tools reach the app through the same host
    let mut tools = rf_app::ToolHost::new(&mut ui).expect("tools");
    // a release build can be inspected only when started with --inspect
    tools.allow_inspection(std::env::args().any(|a| a == "--inspect"));
    tools.set_app_name("modeler");
    if let Some(f) = &mut app.files {
        f.profiler = Some(rf_app::ProfilerFiles::new(&mut tools.profiler, f.parent.clone()));
    }
    // RF_RECORD=file writes the input as a test script (rf-testkit replays it)
    let mut recorder = rf_testkit::Recorder::from_env();

    // the render thread and the present mode, as the environment asks
    // (RF_RENDER_THREAD, RF_PRESENT_MODE)
    renderer = renderer.with_options(&platform, ui.render_threads(), &rf_app::AppOptions::default());
    // frames follow the display: one per display frame while something
    // animates, none (and no timer) while nothing does
    let mut clock = rf_app::FrameClock::new();
    let mut force = true;
    let mut last_cursor = pf::CursorIcon::Default;
    let auto_close = rf_app::auto_close();
    let started = Instant::now();

    'run: loop {
        // wake up for waiting tooltips and the next frame of the playing
        // animation; otherwise sleep until an event. Running transitions
        // need no timer: the display's frame events wake the loop.
        // (the live profiler looks for new records ten times a second)
        let tooltip = widgets.wake_at().map(|t| Duration::from_secs_f64((t - ui.now()).max(0.0)));
        let play = app.playing.map(|next| next.saturating_duration_since(Instant::now()));
        let timeout = [clock.timeout(), tooltip, play, tools.timeout(&ui), auto_close.map(|_| Duration::from_millis(50))].into_iter().flatten().min();
        // (input sent by tools such as rf-inspect comes with the events)
        let events = tools.events(&window, platform.wait_events(timeout));
        app.play(&mut ui, &widgets, &mut timeline, &mut scene);
        for event in events {
            // the display's frame events are the clock's
            if clock.event(window.id(), &event) || tools.event(&mut ui, &event) {
                continue;
            }
            // the timeline takes the wheel over it and its own actions; the
            // rest goes through the widgets as before
            let mut input = |ui: &mut Ui, widgets: &mut Widgets, event: Input| {
                if let Some(r) = recorder.as_mut() {
                    r.record(ui.now(), &event);
                }
                timeline.input(ui, widgets, &mut scene, event)
            };
            let actions = match event {
                pf::Event::CloseRequested { .. } => break 'run,
                pf::Event::Resized { .. } | pf::Event::RedrawRequested { .. } => {
                    force = true;
                    Vec::new()
                }
                pf::Event::PointerMoved { x, y, .. } => {
                    // an outliner row dragged out of the window: its name goes
                    // to the other app as text
                    let tree = modeler::outliner_node(&ui);
                    let from_tree = ui.dragging().is_some_and(|n| ui.context().tree().is_ancestor(tree, n));
                    if from_tree && rf_app::outside(&window, x, y) {
                        let names: Vec<String> = widgets.tree_model(tree).map(|m| m.selected().iter().map(|&i| m.item(i).label.clone()).collect()).unwrap_or_default();
                        let data = pf::MimeData::from_text(&names.join("\n"));
                        rf_app::start_drag_out(&mut ui, &mut window, data, &[pf::DragAction::Copy], None)
                    } else {
                        input(&mut ui, &mut widgets, Input::PointerMove { x, y })
                    }
                }
                pf::Event::PointerLeft { .. } => input(&mut ui, &mut widgets, Input::PointerLeave),
                pf::Event::PointerButton { x, y, button, pressed, mods, .. } => {
                    let button = map_button(button);
                    if pressed {
                        app.history.seal(); // a new press, a new undo step
                    }
                    input(&mut ui, &mut widgets, if pressed { Input::PointerDown { x, y, button, mods: map_mods(mods) } } else { Input::PointerUp { x, y, button } })
                }
                // wheel notches glide, touchpads follow and fling (rf_app::map_event)
                e @ (pf::Event::Wheel { .. } | pf::Event::ScrollPhase { .. }) => rf_app::map_event(&e).map(|i| input(&mut ui, &mut widgets, i)).unwrap_or_default(),
                pf::Event::Key { key, pressed, mods, .. } => {
                    // Shift held during a number-field drag makes it fine;
                    // Ctrl held over the timeline makes the wheel zoom
                    let mut m = map_mods(mods);
                    match key {
                        pf::Key::Shift => m.shift = pressed,
                        pf::Key::Control => m.ctrl = pressed,
                        pf::Key::Alt => m.alt = pressed,
                        _ => {}
                    }
                    ui.set_modifiers(m);
                    // app shortcuts only while no text field is being edited
                    // and no popup is open (Escape closes the popup then)
                    // (a focused outliner takes plain letters to find items)
                    let taken = map_key(&key).is_some_and(|k| widgets.wants_key(&ui, &k, map_mods(mods)));
                    if pressed && !taken && !widgets.popup_open() {
                        match key {
                            pf::Key::Escape if ui.dragging().is_none() => break 'run,
                            pf::Key::Char('t') => app.switch_theme(&mut ui),
                            pf::Key::Char('l') => app.switch_language(&mut ui),
                            pf::Key::Char('r') => dock.restore(&mut ui, &first_layout).expect("a saved layout loads"),
                            pf::Key::Space if mods.ctrl => dock.toggle_maximize_hovered(&mut ui).expect("dock"),
                            _ => {}
                        }
                    }
                    // clipboard in text fields (Cmd on macOS, Ctrl elsewhere)
                    if pressed && mods.command() && ui.editing().is_some() {
                        match key {
                            pf::Key::Char('c') | pf::Key::Char('x') => {
                                if let Some(t) = ui.selected_text() {
                                    window.set_clipboard(&t);
                                    if key == pf::Key::Char('x') {
                                        ui.insert_text("");
                                    }
                                }
                            }
                            pf::Key::Char('v') => window.request_clipboard(),
                            _ => {}
                        }
                    }
                    match map_key(&key) {
                        Some(k) => input(&mut ui, &mut widgets, Input::Key { key: k, pressed, mods: map_mods(mods) }),
                        None => Vec::new(),
                    }
                }
                pf::Event::Text { text, .. } if ui.editing().is_some() => input(&mut ui, &mut widgets, Input::Text(text)),
                pf::Event::ImePreedit { text, .. } => input(&mut ui, &mut widgets, Input::ImePreedit(text)),
                // "Paste value" of the Properties panel asked for the clipboard
                pf::Event::Clipboard { text: Some(text), .. } if app.paste_into.is_some() => {
                    let field = app.paste_into.take().unwrap_or_default();
                    let props = modeler::properties_node(&ui);
                    if !widgets.paste_property(&mut ui, props, &field, &text) {
                        println!("properties: '{text}' does not fit {field}");
                    }
                    widgets.take_actions()
                }
                pf::Event::Clipboard { text: Some(text), .. } => ui.insert_text(&text),
                // drags from other apps: the UI finds the node that takes them
                e @ (pf::Event::DragEnter { .. } | pf::Event::DragMove { .. } | pf::Event::DragLeave { .. } | pf::Event::Drop { .. }) => {
                    let actions = rf_app::map_event(&e).map(|i| input(&mut ui, &mut widgets, i)).unwrap_or_default();
                    rf_app::answer_drag(&ui, &mut window, &e);
                    actions
                }
                pf::Event::DragEnded { action, .. } => {
                    println!("drag out of the window ended: {action:?}");
                    Vec::new()
                }
                pf::Event::Focused { focused, .. } => {
                    access.set_window(&desc.title, focused);
                    Vec::new()
                }
                _ => Vec::new(),
            };
            for a in actions {
                if tool_panel::PROFILER.action(&mut ui, &mut dock, &mut tools.profiler, &a) || tool_panel::INSPECTOR.action(&mut ui, &mut dock, &mut tools.inspector, &a) {
                    continue;
                }
                // View > Edit Layout: the layout editor on or off (Ctrl+Shift+E does the same)
                if &*a.name == "view.edit_layout" && a.event == "click" {
                    if !tools.inspector.is_enabled() {
                        eprintln!("Edit Layout needs debug or editor mode: start the app with RF_MODE=editor");
                    }
                    tools.set_editing(&mut ui, !tools.is_editing());
                    continue;
                }
                if !dock.handle(&mut ui, &a) {
                    app.handle(&mut ui, &mut widgets, &mut timeline, &mut scene, &a);
                }
            }
            for e in timeline.take_events() {
                app.timeline_event(&mut ui, &scene, e);
            }
            // the app owns the clipboard: "Copy value" and "Paste value" of the Properties panel
            if let Some(text) = app.copy.take() {
                window.set_clipboard(&text);
            }
            if std::mem::take(&mut app.want_paste) {
                window.request_clipboard();
            }
            if app.quit {
                break 'run;
            }
        }
        // answers of file dialogs and notifications
        if let Some(f) = &mut app.files {
            f.events(&mut ui, &mut dock, &mut tools.profiler);
        }
        // what a screen reader asked for, as if the user did it
        let mut asked = access.actions(&mut ui);
        asked.retain(|a| !rf_app::clipboard_action(&mut window, &mut ui, a)); // copy, cut, paste: the app owns the clipboard
        for a in widgets.handle_all(&mut ui, asked) {
            if !timeline.handle(&mut ui, &mut widgets, &mut scene, &a) && !dock.handle(&mut ui, &a) {
                app.handle(&mut ui, &mut widgets, &mut timeline, &mut scene, &a);
            }
        }
        if auto_close.is_some_and(|d| started.elapsed() >= d) {
            break;
        }
        // the profiler's own window, when it is in one (it draws by itself)
        force |= tools.frame(&mut platform, &renderer, &mut ui);
        // All input of this turn is in. May the window draw now? If a
        // frame is still on its way to the screen, the display's next
        // frame event wakes the loop, and what came meanwhile is in that
        // frame. The UI clock is at the time the frame will be shown.
        if !clock.begin(&mut window, &mut renderer, &mut ui) {
            continue;
        }
        // render only when the picture would change (idle = no work)
        let (pw, ph) = window.physical_size();
        let scale = window.scale();
        // 3D views that changed (size, frame, camera) are drawn again (on
        // the render thread when there is one: `Renderer::targets`)
        let views_changed = app.views.update(&mut ui, scale, renderer.targets().as_mut());
        // Attach into the panel, a hidden panel goes, the menu's check marks
        tool_panel::PROFILER.frame(&mut ui, &mut dock, &mut tools.profiler);
        tool_panel::INSPECTOR.frame(&mut ui, &mut dock, &mut tools.inspector);
        // the check mark of View > Edit Layout follows the editor
        if let Some(item) = ui.find("edit-layout")
            && check::checked(&ui, item) != tools.is_editing()
        {
            let _ = check::set_checked(&mut ui, item, tools.is_editing());
        }
        let changed = ui.needs_render(pw as f32 / scale, ph as f32 / scale);
        // after the update: new dock areas start to grow in, popups and
        // tooltips find their place
        let widgets_changed = widgets.frame(&mut ui);
        // Edit > Undo and Redo follow the history
        app.history.frame(&mut ui);
        // waveforms, film strips and curves are made for the zoom and the size
        // (and the view scrolls while keys or the playhead are dragged past its edge)
        let timeline_changed = timeline.frame(&mut ui, &widgets, &mut scene);
        for e in timeline.take_events() {
            app.timeline_event(&mut ui, &scene, e);
        }
        let dirty = dock.frame(&mut ui) || widgets_changed || timeline_changed || changed || views_changed || force;
        rf_app::update_access(&mut access, &window, &ui, dirty);
        if !dirty {
            clock.end(&mut window, &mut renderer, &ui, false);
            continue;
        }
        force = false;
        let t = Instant::now();
        if let Err(e) = tools.draw(&mut renderer, &mut ui, &mut window, pw, ph, scale) {
            eprintln!("render failed: {e}");
        }
        if std::env::var("RF_VERBOSE").is_ok() {
            let st = ui.stats();
            println!("frame {pw}x{ph} @{scale} ({}): layout {} us (relayout {}), frame total {} us", renderer.name(), st.layout_micros, st.relayout, t.elapsed().as_micros());
        }
        // the frame is out: while something animates, the next one is
        // asked of the display
        clock.end(&mut window, &mut renderer, &ui, true);
        force |= renderer.take_skipped();
        // the input method is on only while a text field is edited, and its
        // candidate window sits at the caret
        window.set_ime_allowed(ui.editing().is_some());
        if let Some(r) = ui.ime_area() {
            window.set_ime_cursor_area(r.x, r.y, r.width, r.height);
        }
        let cursor = cursor_icon(&ui);
        if cursor != last_cursor {
            window.set_cursor(cursor);
            last_cursor = cursor;
        }
        for w in ui.take_warnings() {
            eprintln!("warning: {w}");
        }
    }
    if std::env::var("RF_VERBOSE").is_ok() {
        println!("panel layout: {}", dock.save(&ui));
    }
}

struct App {
    theme: &'static str,
    lang: &'static str,
    /// File > Quit was chosen.
    quit: bool,
    views: views::Views,
    /// The drag offset of the last orbit step.
    drag_last: (f32, f32),
    /// While the animation plays: when the next frame is due.
    playing: Option<Instant>,
    /// Undo and redo: panel edits, timeline keys, outliner moves.
    history: history::History,
    /// Text to put on the clipboard ("Copy value" in the Properties panel).
    copy: Option<String>,
    /// The field "Paste value" was chosen for: it gets the clipboard text when it arrives.
    paste_into: Option<String>,
    want_paste: bool,
    /// File > Open… and File > Save (None in tests: no system services).
    files: Option<Files>,
}

impl App {
    /// The app for a loaded modeler (dark, English).
    fn new(ui: &Ui, scene: &Timeline) -> App {
        let mut views = views::Views::new();
        views.set_frame(scene.playhead);
        App { theme: "dark", lang: "en", quit: false, views, drag_last: (0.0, 0.0), playing: None, copy: None, paste_into: None, want_paste: false, history: history::History::new(ui), files: None }
    }

    fn switch_theme(&mut self, ui: &mut Ui) {
        self.theme = if self.theme == "dark" { "light" } else { "dark" };
        modeler::set_theme(ui, self.theme);
    }

    fn switch_language(&mut self, ui: &mut Ui) {
        // (every language is loaded with its file: modeler::open; the inspector's Lang tab switches too)
        self.lang = if ui.language() == Some("en") { "de" } else { "en" };
        ui.use_language(self.lang).expect("the modeler loads its languages");
    }

    /// Show a frame of the animation: the timeline, the Frame field and the 3D views.
    fn show_frame(&mut self, ui: &mut Ui, widgets: &Widgets, timeline: &mut TimelineView, scene: &mut Timeline, frame: f64) {
        timeline.set_playhead(ui, widgets, scene, frame).expect("timeline");
        self.frame_changed(ui, scene.playhead);
    }

    /// The playhead is at `frame` now: the Frame field and the 3D views follow.
    fn frame_changed(&mut self, ui: &mut Ui, frame: f64) {
        self.views.set_frame(frame);
        if let Some(field) = ui.find("frame") {
            let _ = number::set_value(ui, field, frame);
        }
    }

    /// While playing: show the next frame when it is due. The work area loops.
    fn play(&mut self, ui: &mut Ui, widgets: &Widgets, timeline: &mut TimelineView, scene: &mut Timeline) {
        let Some(due) = self.playing else { return };
        let now = Instant::now();
        if now < due {
            return;
        }
        let (first, last) = scene.work_area;
        let next = if scene.playhead >= last || scene.playhead < first { first } else { scene.playhead + 1.0 };
        self.show_frame(ui, widgets, timeline, scene, next);
        // keep the pace; after a long stop start counting from now
        let step = Duration::from_secs_f64(1.0 / scene.fps);
        self.playing = Some(if now > due + 4 * step { now + step } else { due + step });
    }

    /// The user did something in the timeline (it changed `scene` itself).
    fn timeline_event(&mut self, ui: &mut Ui, scene: &Timeline, e: rf_timeline::Event) {
        // every timeline edit is undoable
        self.history.timeline_event(&e);
        match e {
            rf_timeline::Event::Playhead(frame) => self.frame_changed(ui, frame),
            rf_timeline::Event::ViewChanged | rf_timeline::Event::SelectionChanged => {}
            rf_timeline::Event::Edit(edit) => println!("timeline: {}", edit.label()),
            e => println!("timeline: {e:?} ({} keys selected)", scene.selected_keys()),
        }
    }

    /// App logic: what the named actions from the markup do.
    fn handle(&mut self, ui: &mut Ui, widgets: &mut Widgets, timeline: &mut TimelineView, scene: &mut Timeline, a: &Action) {
        let name = &*a.name;
        // Edit > Undo and Redo; panel changes are recorded and go on below
        let mut parts = history::Parts { ui, widgets, timeline, scene };
        if self.history.action(&mut parts, a) {
            return;
        }
        let history::Parts { ui, widgets, timeline, scene } = parts;
        if name == "anim.frame" && a.event == "change" {
            // the Frame field: the timeline shows the same frame
            let frame = number::value(ui, a.node);
            self.show_frame(ui, widgets, timeline, scene, frame);
            return;
        }
        if name.starts_with("outliner.") {
            self.outliner(history::Parts { ui, widgets, timeline, scene }, a);
            return;
        }
        if name == "props" {
            self.properties(ui, widgets);
            return;
        }
        if a.event == "change" {
            self.changed(ui, a);
            return;
        }
        if name == "view.drag" {
            // drag in the perspective view: orbit
            if a.event == "drag-start" {
                self.drag_last = (0.0, 0.0);
            }
            self.views.orbit(a.dx - self.drag_last.0, a.dy - self.drag_last.1);
            self.drag_last = (a.dx, a.dy);
            return;
        }
        if name == "view.press" {
            // right-click in a view: its context menu
            if a.button == 1
                && let Some(menu) = ui.find("view-menu")
            {
                widgets.open_context_menu(ui, menu, a.x, a.y).expect("context menu");
            }
            return;
        }
        if a.event != "click" {
            return;
        }
        if name.starts_with("tool.") {
            // the toolbar checked the tool; the tool column shows it too (and the other way)
            for class in ["tool", "button"] {
                for n in ui.find_by_class(class) {
                    if on_click(ui, n).as_deref() == Some(name) {
                        let _ = rf_widgets::toolbar::set_checked(ui, n);
                    }
                }
            }
        } else if name == "view.focus" {
            select_one(ui, "view", "active", a.node);
        } else if name == "anim.start" {
            self.show_frame(ui, widgets, timeline, scene, scene.work_area.0);
        } else if name == "anim.end" {
            self.show_frame(ui, widgets, timeline, scene, scene.work_area.1);
        } else if name == "anim.play" {
            self.playing = if self.playing.is_some() { None } else { Some(Instant::now()) };
            let _ = ui.set_class(a.node, "active", self.playing.is_some());
        } else if name == "file.quit" {
            self.quit = true;
        } else if name == "file.open"
            && let Some(f) = &mut self.files
        {
            f.open();
        } else if name == "file.save"
            && let Some(f) = &mut self.files
        {
            f.save();
        } else if name == "object.smooth" {
            // a menu item with a check mark: flip it
            let _ = check::set_checked(ui, a.node, !check::checked(ui, a.node));
        }
        println!("action: {name}");
    }

    /// The outliner (a tree-view with a TreeModel) and its search box.
    fn outliner(&mut self, parts: history::Parts, a: &Action) {
        let history::Parts { ui, widgets, timeline, scene } = parts;
        let tree = modeler::outliner_node(ui);
        let name = a.name.strip_prefix("outliner.").unwrap_or_default();
        match (name, a.event) {
            // the search box filters the tree: matches and their parents show
            ("filter", _) => {
                let text = ui.get(a.node, atoms::TEXT).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
                let _ = ui.set(tree, "filter", text);
            }
            ("select", _) => {
                // the status bar is bound to this data path
                let Some(m) = widgets.tree_model(tree) else { return };
                let text = m.active().map(|i| m.item(i).label.clone()).unwrap_or_default();
                let verts = text.len() * 4; // demo value
                ui.set_data("status.args", format!("name={text}; verts={verts}"));
                println!("outliner: {} selected", m.selection().len());
            }
            ("move", _) => {
                // the tree only asks; the app moves the items in its model,
                // as a step that can be undone
                if let Some(TreeEvent::Move(m)) = widgets.tree_event(tree).cloned() {
                    println!("outliner: moved {} item(s) {:?}", m.items.len(), m.position);
                    self.history.move_items(&mut history::Parts { ui, widgets, timeline, scene }, tree, m);
                }
            }
            ("rename" | "toggle", _) => println!("outliner: {:?}", widgets.tree_event(tree)),
            // files dropped from another app: one object per file
            ("files", "drop") => {
                let Some(m) = widgets.tree_model_mut(tree) else { return };
                let Some(&scene) = m.roots().first() else { return };
                for path in a.payload.as_str().unwrap_or_default().lines() {
                    let name = std::path::Path::new(path).file_name().map_or(path.into(), |n| n.to_string_lossy());
                    let item = m.add_with_icon(Some(scene), name.to_string(), "ol-mesh");
                    m.set_flag(item, 0, true);
                    println!("outliner: added {path}");
                }
            }
            ("menu", _) => {
                if let Some(menu) = ui.find("outliner-menu") {
                    widgets.open_context_menu(ui, menu, a.x, a.y).expect("context menu");
                }
            }
            // the outliner's context menu
            ("rename-item", _) => {
                if let Some(item) = widgets.tree_model(tree).and_then(|m| m.active()) {
                    let _ = widgets.tree_rename(ui, tree, item);
                }
            }
            ("expand-all" | "collapse-all", _) => {
                let Some(m) = widgets.tree_model_mut(tree) else { return };
                for item in m.selected() {
                    m.set_expanded_all(item, name == "expand-all");
                }
            }
            ("delete", _) => {
                let Some(m) = widgets.tree_model_mut(tree) else { return };
                for item in m.selected() {
                    m.remove(item);
                }
            }
            _ => {}
        }
    }

    /// The Properties panel (a property-grid) has news. A real app
    /// changes its objects here: live for a preview, with an undo step for
    /// a commit (`old` is the value before the drag).
    fn properties(&mut self, ui: &mut Ui, widgets: &mut Widgets) {
        let grid = modeler::properties_node(ui);
        for e in widgets.property_events(grid) {
            match e {
                PropertyEvent::Change(c) if c.commit => {
                    if let Some(g) = widgets.property_grid(grid) {
                        self.history.grid_change(grid, g, &c);
                    }
                    println!("property: {} = {:?} (was {:?}): one undo step", c.field, c.value, c.old)
                }
                PropertyEvent::Change(_) => {} // a live preview while dragging
                PropertyEvent::Copy { text, .. } => self.copy = Some(text),
                PropertyEvent::Paste { field } => {
                    self.paste_into = Some(field);
                    self.want_paste = true;
                }
                PropertyEvent::Browse { field } => println!("property: browse for {field}"),
            }
        }
    }

    /// A widget changed its value: show what the app would do with it.
    fn changed(&mut self, ui: &mut Ui, a: &Action) {
        let name = &*a.name;
        let id = ui.get(a.node, atoms::ID).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        let value = match name {
            "shading" => format!("{} (option {:?})", select::value(ui, a.node), select::index(ui, a.node)),
            "snap" => format!("{}", check::checked(ui, a.node)),
            // a toolbar's group: the target is the checked button
            "tool" => on_click(ui, a.target).unwrap_or_default(),
            _ => format!("{}", number::value(ui, a.node)),
        };
        println!("change: {name} {id} = {value}");
    }
}

/// File > Open… and File > Save with the system's dialogs (rf-services).
/// A "scene" here is the panel layout: Save writes it to a file and shows
/// a notification with a button that opens the folder; Open loads it back.
struct Files {
    services: rf_services::Services,
    parent: rf_services::ParentWindow,
    open: Option<rf_services::RequestId>,
    save: Option<rf_services::RequestId>,
    /// The last "saved" notification and the file it is about.
    saved: Option<(rf_services::RequestId, std::path::PathBuf)>,
    /// The profiler's Save, Load and Export JSON.
    profiler: Option<rf_app::ProfilerFiles>,
}

impl Files {
    fn new(services: rf_services::Services, parent: rf_services::ParentWindow) -> Files {
        Files { services, parent, open: None, save: None, saved: None, profiler: None }
    }

    fn dialog(&self, title: &str) -> rf_services::FileDialog {
        rf_services::FileDialog::new(title).filter("Panel layouts", &["*.layout"]).filter("All files", &["*"]).parent(self.parent.clone())
    }

    fn open(&mut self) {
        self.open = Some(self.services.open_files(&self.dialog("Open a layout")));
    }

    fn save(&mut self) {
        self.save = Some(self.services.save_file(&self.dialog("Save the layout").name("modeler.layout")));
    }

    fn events(&mut self, ui: &mut Ui, dock: &mut Dock, profiler: &mut rf_profiler::Profiler) {
        use rf_services::Event;
        if let Some(p) = &mut self.profiler {
            p.ask(profiler, &mut self.services);
        }
        for e in self.services.take_events() {
            if self.profiler.as_mut().is_some_and(|p| p.answer(profiler, ui, &e)) {
                continue;
            }
            match e {
                Event::Files { request, paths } if Some(request) == self.open => {
                    let Some(path) = paths.first() else { continue }; // cancelled
                    match std::fs::read_to_string(path).map_err(|e| e.to_string()).and_then(|t| dock.restore(ui, t.trim()).map_err(|e| e.to_string())) {
                        Ok(()) => println!("opened {}", path.display()),
                        Err(e) => eprintln!("cannot open {}: {e}", path.display()),
                    }
                }
                Event::Files { request, paths } if Some(request) == self.save => {
                    let Some(path) = paths.first() else { continue };
                    if let Err(e) = std::fs::write(path, dock.save(ui)) {
                        eprintln!("cannot save {}: {e}", path.display());
                        continue;
                    }
                    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    let n = rf_services::Notification::new("Layout saved", &name).icon("document-save").action("show", "Show folder");
                    self.saved = Some((self.services.notify(&n), path.clone()));
                }
                Event::NotificationAction { request, action } if action == "show" && self.saved.as_ref().is_some_and(|s| s.0 == request) => {
                    let folder = self.saved.as_ref().and_then(|s| s.1.parent()).map(std::path::Path::to_path_buf).unwrap_or_default();
                    if let Err(e) = self.services.open_path(&folder) {
                        eprintln!("{e}");
                    }
                }
                Event::Failed { error, .. } => eprintln!("{error}"),
                _ => {}
            }
        }
    }
}

fn on_click(ui: &Ui, n: NodeId) -> Option<String> {
    match ui.context().get_set(n, atoms::ON_CLICK) {
        Some(Value::String(s)) => Some(s.to_string()),
        _ => None,
    }
}

/// Give `flag` to `chosen` and take it from every other node with `class`.
fn select_one(ui: &mut Ui, class: &str, flag: &str, chosen: NodeId) {
    for n in ui.find_by_class(class) {
        let _ = ui.set_class(n, flag, n == chosen);
    }
}
