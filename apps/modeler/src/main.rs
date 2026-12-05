//! The renderfi modeler: a small 3D modeler in a native window or a browser.
//!
//!   cargo run --release -p modeler
//!
//! The framework gives the windows, the panels, the widgets and the 3D
//! pipeline. Everything about modeling is app code in this folder, written
//! on the public API as an example of an app with widgets of its own:
//!
//! - `crates/mesh`: the polygon mesh, the edit tools, picking, the scene,
//!   OBJ and glTF (no renderfi in it);
//! - `doc.rs`: the document all views share, with undo by snapshot;
//! - `viewport.rs`: `<viewport-3d>`, a native widget: camera, picking,
//!   tools, overlays; `gizmo.rs`: the move, rotate and scale handles;
//!   `nav.rs`: the camera; `shading.rs`: the shading modes as draws;
//! - `views.rs`: fills the views' pictures (GPU render targets, or the CPU);
//! - `panels.rs`: outliner, Properties, header and status bar bound to
//!   the document; `files.rs`: the File menu; `anim.rs`: the animations
//!   in the timeline; `materials.rs`: the Materials panel; `history.rs`:
//!   the undo stack.
//!
//! In a 3D view (keys go to the view under the pointer):
//!
//! - camera: middle button orbits, Shift + middle pans, Ctrl + middle or
//!   the wheel zooms (Alt + left button also orbits; the header has a Maya
//!   preset); two fingers on a touchpad orbit, a pinch zooms; Alt+1, 3, 7:
//!   front, right, top (with Ctrl: the other side), Alt+5: perspective or
//!   orthographic; Home: frame all objects; F: focus on the selection; click the axes in the corner;
//!   the number pad does the same: 1, 3, 7 (with Ctrl: the other side), 5
//!   and `.` (focus);
//!   Shift+F: fly (W A S D Q E, the mouse looks, Esc ends);
//! - shading: Z opens a pie (or 1 to 4 in object mode): wireframe, solid,
//!   material, x-ray; each view has its own dropdown;
//! - select: click, Shift+click adds or takes away, drag a box, Ctrl+drag a
//!   lasso, A all, Alt+A none, Ctrl+I invert, L linked (edit mode);
//! - Tab: object mode or edit mode; 1, 2, 3: vertices, edges, faces;
//! - move, turn, scale: drag the gizmo, or G, R, S, then X, Y, Z for an
//!   axis (Shift: the plane), Ctrl snaps, type a number, Enter or click
//!   confirms, Esc or right click cancels;
//! - edit mode: E extrude, I inset, Ctrl+B bevel, Ctrl+R loop cut (the
//!   edge under the pointer), M merge, X delete, Shift+D duplicate,
//!   Shift+N recalculate normals, Alt+N flip; more in the Mesh menu;
//! - Shift + right click puts the 3D cursor; right click opens a menu;
//! - K (or I in object mode) puts keys on the selected objects in the
//!   active animation (the timeline shows and plays it); Space plays and
//!   pauses.
//!
//! Elsewhere: Ctrl+Z, Ctrl+Shift+Z and Ctrl+Y undo and redo every edit
//! (Edit > Undo names the step); F5 = switch theme, F6 = switch language,
//! F7 = back to the first panel layout, Ctrl+Space = maximize the 3D view
//! under the pointer (and back), or the panel under it, Ctrl+Shift+P = the profiler, Ctrl+Q = quit.
//! The outliner shows the scene: click to select, F2 or a double-click
//! renames, drag a row onto another to make it its child, the eye and the
//! lock switch visibility and selectability; drop OBJ or glTF files on it
//! to add them. The Properties panel edits the transform and the material
//! of the active object.
//! File > Open… reads `.rfscene`, `.obj`, `.gltf` and `.glb`; Save writes a
//! scene; Export writes an OBJ (system file dialogs, rf-services).
//! View > Edit Layout (Ctrl+Shift+E) starts the layout editor: click an
//! element to select it, drag its handles, drag it to another place; the
//! inspector's panel has the palette, the properties and the diff with
//! Save (it writes examples/modeler when `RF_ASSETS_DIR` points there).
//! `MODELER_LAYOUT=<text>` starts with a saved panel layout; the layout is
//! printed at exit when `RF_VERBOSE` is set. `RF_RECORD=<file>` writes the
//! input as a script that a test can play with `rf_testkit::TestApp::replay`.
//!
//! Rendering: the GPU of the system (Vulkan, Direct3D 12, Metal, WebGPU).
//! The 3D views are render targets the GPU draws (4x MSAA). Built with
//! the feature `cpu-renderer`, the CPU reference renderer (fatmap) is the
//! fallback without a GPU (`RF_RENDERER=cpu` forces it), and soft3d draws
//! the same scenes (see views.rs).
//!
//! The web: `scripts/build_web.sh modeler`, then
//! `python3 scripts/serve_web.py out/web/modeler`. File > Open is the
//! browser's file picker, Save and Export are downloads, and there are no
//! developer tools (docs/guide/custom-widgets-modeler.md).
//!
//! This file is the app's loop, as an `rf_app::App`: the parts of one
//! turn, which `rf_app::run` puts together natively and the page drives on
//! the web. renderfi itself has no OS code: the app maps rf-platform
//! events to renderfi input and hands frames to a renderer.

mod modeler;
mod history;
#[cfg(test)]
mod tests;

// region: include-assets
// The files of examples/modeler, embedded by build.rs (rf-bundle): `static ASSETS`.
include!(concat!(env!("OUT_DIR"), "/assets.rs"));
// endregion
mod anim;
mod doc;
mod files;
mod gizmo;
mod layouts;
mod materials;
mod nav;
mod panels;
mod shading;
mod viewport;
mod tool_panel;
mod views;

use renderfi::{Action, Input, NodeId, Ui, atoms};
use rf_platform as pf;
use rf_app::{Renderer, cursor_icon, map_button, map_key, map_mods};
use rf_widgets::dock::Dock;
use timeline::{Timeline, TimelineView};
use rf_widgets::property_grid::PropertyEvent;
use rf_widgets::{Widgets, check, number, select};
use viewport::Viewport;
use renderfi::time::Instant;
use rf_app::Flow;
use std::time::Duration;

fn main() {
    if let Err(e) = rf_app::run(ModelerApp(None)) {
        eprintln!("cannot open a window: {e}");
        std::process::exit(1);
    }
}

/// The modeler for `rf_app::run`: nothing until `init`. Natively `run` is
/// the loop; on the web the page runs each turn (docs/platforms/web.md).
struct ModelerApp(Option<Box<Running>>);

/// What the loop keeps from turn to turn.
struct Running {
    // before the window: it is dropped (and its surface freed) first
    renderer: Renderer,
    window: pf::Window,
    title: String,
    access: rf_app::rf_access::Bridge,
    ui: Ui,
    clipboard: rf_app::ClipboardHost,
    widgets: Widgets,
    timeline: TimelineView,
    scene: Timeline,
    app: App,
    dock: Dock,
    first_layout: String,
    recorder: Option<rf_testkit::Recorder>,
    clock: rf_app::FrameClock,
    force: bool,
    last_cursor: pf::CursorIcon,
    auto_close: Option<Duration>,
    started: Instant,
}

impl rf_app::App for ModelerApp {
    fn init(&mut self, platform: &mut pf::Platform) -> Result<(), pf::Error> {
        let desc = pf::WindowDesc { title: "renderfi Modeler".into(), width: 1600, height: 1000, app_id: "renderfi.modeler".into(), fullscreen: cfg!(target_os = "android"), ..Default::default() };
        let window = platform.create_window(&desc)?;
        let mut renderer = Renderer::new(&window);
        println!("window system: {:?}, renderer: {}", platform.backend(), renderer.name());
        // screen readers (Orca): off until one runs
        let access = rf_app::accessibility(platform, &desc.title);

        let mut ui = Ui::new();
        // the system asks for less motion: scrolls jump instead of gliding
        ui.set_reduced_motion(platform.appearance().reduced_motion);
        // copy and paste of text fields through the window's clipboard (and
        // the primary selection on Linux)
        ui.set_primary_selection(rf_app::has_primary_selection(platform));
        let clipboard = rf_app::ClipboardHost::new();
        // region: use-assets
        // examples/modeler is in the binary (build.rs); RF_ASSETS_DIR=examples/modeler
        // reads the files from disk instead and reloads CSS, languages and icons live
        rf_app::use_assets(&mut ui, platform, renderfi::BundleAssets::new(ASSETS));
        // endregion
        // the widgets (menus, fields, popups, tooltips), and the timeline
        // panel (crates/timeline) with the animation it shows
        // region: register-viewport
        // the document, and the app's own widget type that shows it: registered
        // before the markup that uses it (`<viewport-3d>`) is loaded
        let doc = doc::Doc::new().shared();
        viewport::register(&mut ui, doc.clone());
        // files the user opens are read on a thread by the asset loader
        files::Loader::install(&mut ui);
        let modeler::Modeler { mut widgets, mut timeline, mut scene, .. } = modeler::open(&mut ui, "dark", "en");
        // endregion
        let mut app = App::new(&mut ui, &mut widgets, &mut timeline, &mut scene, doc);
        ui.set_data("status.backend", format!("backend: {}", renderer.name()));
        // file dialogs and notifications (File > Open…, Save, Export): nothing
        // runs until first used; answers wake the loop
        app.files = Some(files::Dialogs::new(rf_app::services(platform, rf_services::Options::new("renderfi.modeler", &desc.title)), rf_app::parent_window(&window)));
        // the dock moves and resizes the panels; it gets every action first
        let dock_node = modeler::dock_node(&ui);
        let mut dock = Dock::attach(&mut ui, dock_node).expect("dock");
        let first_layout = dock.save(&ui);
        if let Ok(layout) = std::env::var("MODELER_LAYOUT")
            && let Err(e) = dock.restore(&mut ui, &layout)
        {
            eprintln!("MODELER_LAYOUT: {e}");
        }

        // the profiler: Ctrl+Shift+P shows and hides it; the View menu puts it
        // over the window, into a dock panel or into its own window
        // (RF_PROFILE=window starts there); Save and Load use the file dialogs
        // the inspector: Ctrl+Shift+C picks an element, Ctrl+Shift+I shows and
        // hides it; Ctrl+Shift+E starts the layout editor; `rf-inspect` and
        // other tools reach the app through the inspection protocol (a release
        // build only when started with --inspect). They are add-ins of the UI:
        // the loop below has no line for them.
        let inspect = std::env::args().any(|a| a == "--inspect");
        let protocol = if inspect { rf_app::tools::Protocol::LocalOnlyInRelease } else { rf_app::tools::Protocol::LocalOnly };
        rf_app::tools::install_with(&mut ui, rf_app::tools::Tools { protocol, ..Default::default() });
        rf_app::tools::set_app_name(&mut ui, "modeler");
        // (the web build has no developer tools: no menu items for them)
        #[cfg(target_arch = "wasm32")]
        tool_panel::remove_menu(&mut ui);
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(f) = &mut app.files {
            f.profiler = rf_app::tools::with_profiler(&mut ui, |p, _| rf_app::ProfilerFiles::new(&mut p.tool, f.parent.clone()));
        }
        // RF_RECORD=file writes the input as a test script (rf-testkit replays it)
        let recorder = rf_testkit::Recorder::from_env();

        // the render thread and the present mode, as the environment asks
        // (RF_RENDER_THREAD, RF_PRESENT_MODE)
        renderer = renderer.with_options(platform, ui.render_threads(), &rf_app::AppOptions::from_env());
        // frames follow the display: one per display frame while something
        // animates, none (and no timer) while nothing does
        let clock = rf_app::FrameClock::new();
        let auto_close = rf_app::auto_close();
        let started = Instant::now();
        self.0 = Some(Box::new(Running {
            renderer,
            window,
            title: desc.title,
            access,
            ui,
            clipboard,
            widgets,
            timeline,
            scene,
            app,
            dock,
            first_layout,
            recorder,
            clock,
            force: true,
            last_cursor: pf::CursorIcon::Default,
            auto_close,
            started,
        }));
        Ok(())
    }

    /// Wake up for waiting tooltips and the next frame of the playing
    /// animation; otherwise sleep until an event. Running transitions need
    /// no timer: the display's frame events wake the loop.
    fn timeout(&self) -> Option<Duration> {
        let Running { ui, widgets, app, clock, auto_close, .. } = &**self.0.as_ref()?;
        let tooltip = widgets.wake_at().map(|t| Duration::from_secs_f64((t - ui.now()).max(0.0)));
        let play = app.playing.as_ref().map(|_| Duration::from_secs_f64(1.0 / 60.0));
        // (files on their way in are looked for often)
        let loading = app.loader.is_loading().then(|| Duration::from_millis(20));
        [clock.timeout(), tooltip, play, loading, auto_close.map(|_| Duration::from_millis(50))].into_iter().flatten().min()
    }

    /// First in each turn: the playing animation moves on.
    fn begin(&mut self, _: &mut pf::Platform, events: Vec<pf::Event>) -> Vec<pf::Event> {
        if let Some(r) = &mut self.0 {
            let Running { ui, widgets, timeline, scene, app, .. } = &mut **r;
            app.play(ui, widgets, timeline, scene);
        }
        events
    }

    fn event(&mut self, _: &mut pf::Platform, event: pf::Event) -> Flow {
        let Some(r) = &mut self.0 else { return Flow::Continue };
        let Running { window, title, access, ui, clipboard, widgets, timeline, scene, app, dock, first_layout, recorder, clock, force, .. } = &mut **r;
        // the display's frame events are the clock's, and so are the
        // tools' events (their shortcuts, their windows)
        if clock.event(window.id(), &event) {
            return Flow::Continue;
        }
        // the timeline takes the wheel over it and its own actions; the
        // rest goes through the widgets as before
        let mut input = |ui: &mut Ui, widgets: &mut Widgets, event: Input| {
            if let Some(r) = recorder.as_mut() {
                r.record(ui.now(), &event);
            }
            timeline.input(ui, widgets, scene, event)
        };
        let actions = match event {
            pf::Event::CloseRequested { .. } => return Flow::Exit,
            pf::Event::Resized { .. } | pf::Event::RedrawRequested { .. } => {
                *force = true;
                Vec::new()
            }
            pf::Event::PointerMoved { x, y, .. } => {
                app.pointer = (x, y);
                // an outliner row dragged out of the window: its name goes
                // to the other app as text
                let tree = modeler::outliner_node(ui);
                let from_tree = ui.dragging().is_some_and(|n| ui.context().tree().is_ancestor(tree, n));
                if from_tree && rf_app::outside(window, x, y) {
                    let names: Vec<String> = widgets.tree_model(tree).map(|m| m.selected().iter().map(|&i| m.item(i).label.clone()).collect()).unwrap_or_default();
                    let data = pf::MimeData::from_text(&names.join("\n"));
                    rf_app::start_drag_out(ui, window, data, &[pf::DragAction::Copy], None)
                } else {
                    input(ui, widgets, Input::PointerMove { x, y })
                }
            }
            pf::Event::PointerLeft { .. } => input(ui, widgets, Input::PointerLeave),
            pf::Event::PointerButton { x, y, button, pressed, mods, .. } => {
                let button = map_button(button);
                if pressed {
                    app.history.seal(); // a new press, a new undo step
                }
                input(ui, widgets, if pressed { Input::PointerDown { x, y, button, mods: map_mods(mods) } } else { Input::PointerUp { x, y, button } })
            }
            // fingers and pens (a touch screen: iOS, a phone's browser, a
            // tablet): the UI makes taps into clicks and drags into scrolls
            // or drags of the widget under them (a 3D view orbits)
            e @ pf::Event::Pointer { phase, .. } => {
                if phase == pf::PointerPhase::Down {
                    app.history.seal(); // a new touch, a new undo step
                }
                rf_app::map_event(&e).map(|i| input(ui, widgets, i)).unwrap_or_default()
            }
            // two fingers on a touchpad over a 3D view turn its camera
            // (Shift: pan is the mouse's job; Ctrl: zoom), a pinch zooms
            pf::Event::Wheel { dx, dy, mods, source: pf::WheelSource::Touchpad, .. } if app.view_at(ui).is_some() && !widgets.popup_open() => {
                app.with_view(ui, None, |v, cx| if mods.ctrl { v.pinch(cx, dy * 0.01) } else { v.touch_orbit(cx, -dx, -dy) });
                ui.take_actions()
            }
            pf::Event::Pinch { delta, .. } if app.view_at(ui).is_some() => {
                app.with_view(ui, None, |v, cx| v.pinch(cx, delta));
                ui.take_actions()
            }
            // region: fly-events
            // fly mode: the pointer is locked and sends its motion
            pf::Event::PointerDelta { dx, dy, .. } => {
                app.with_view(ui, app.fly, |v, cx| v.fly_look(cx, dx, dy));
                Vec::new()
            }
            pf::Event::PointerLockChanged { locked: false, .. } => {
                app.with_view(ui, app.fly, |v, cx| v.stop_flying(cx));
                ui.take_actions()
            }
            // endregion
            // wheel notches glide, touchpads follow and fling (rf_app::map_event)
            e @ (pf::Event::Wheel { .. } | pf::Event::ScrollPhase { .. }) => rf_app::map_event(&e).map(|i| input(ui, widgets, i)).unwrap_or_default(),
            // Space plays and pauses (Ctrl+Space maximizes a panel)
            pf::Event::Key { key: pf::Key::Space, pressed, mods, .. } if !mods.ctrl && !mods.alt && ui.editing().is_none() && !widgets.popup_open() => {
                if pressed {
                    app.toggle_play(ui, widgets, timeline, scene);
                }
                Vec::new()
            }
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
                let taken = map_key(&key).is_some_and(|k| widgets.wants_key(ui, &k, map_mods(mods)));
                let free = !taken && !widgets.popup_open() && ui.editing().is_none();
                if pressed && free {
                    match key {
                        pf::Key::F(5) => app.switch_theme(ui),
                        pf::Key::F(6) => app.switch_language(ui),
                        pf::Key::F(7) => dock.restore(ui, first_layout).expect("a saved layout loads"),
                        // over a 3D view: that view fills the area (and back); elsewhere the panel does
                        // (the guard does the view's part: it is true when the pointer is not over a view)
                        pf::Key::Space if mods.ctrl && !app.toggle_maximize_view(ui, true) => dock.toggle_maximize_hovered(ui).expect("dock"),
                        _ => {}
                    }
                }
                // the 3D view under the pointer gets the key first: its
                // tools use plain letters (G, R, S, X, Y, Z...)
                // The number pad picks the views, as in Blender: the
                // viewport has them on Alt+digit. `.` is F (focus),
                // but a running tool takes it first for a typed number.
                let in_view = free
                    && match key {
                        pf::Key::Numpad(c @ ('1' | '3' | '5' | '7')) => app.view_key(ui, &renderfi::Key::Char(c), renderfi::Modifiers { alt: true, ..map_mods(mods) }, pressed),
                        pf::Key::Numpad('.') => ['.', 'f'].into_iter().any(|c| app.view_key(ui, &renderfi::Key::Char(c), renderfi::Modifiers::default(), pressed)),
                        _ => map_key(&key).is_some_and(|k| app.view_key(ui, &k, map_mods(mods), pressed)),
                    };
                match map_key(&key) {
                    // what the view sent (a new shading mode, fly mode)
                    _ if in_view => ui.take_actions(),
                    Some(k) => input(ui, widgets, Input::Key { key: k, pressed, mods: map_mods(mods) }),
                    None => Vec::new(),
                }
            }
            pf::Event::Text { text, .. } if ui.takes_text() => input(ui, widgets, Input::Text(text)),
            pf::Event::ImePreedit { text, .. } => input(ui, widgets, Input::ImePreedit(text)),
            pf::Event::ImeFinish { .. } => input(ui, widgets, Input::ImeFinish),
            // "Paste value" of the Properties panel asked for the clipboard
            pf::Event::Clipboard { text: Some(text), .. } if app.paste_into.is_some() => {
                let field = app.paste_into.take().unwrap_or_default();
                let props = modeler::properties_node(ui);
                if !widgets.paste_property(ui, props, &field, &text) {
                    println!("properties: '{text}' does not fit {field}");
                }
                widgets.take_actions()
            }
            // pasted text for a text field (`ClipboardHost` asked for it)
            e @ (pf::Event::Clipboard { .. } | pf::Event::ClipboardData { .. }) => clipboard.answer(ui, &e).unwrap_or_default(),
            // drags from other apps: the UI finds the node that takes them
            e @ (pf::Event::DragEnter { .. } | pf::Event::DragMove { .. } | pf::Event::DragLeave { .. } | pf::Event::Drop { .. }) => {
                let actions = rf_app::map_event(&e).map(|i| input(ui, widgets, i)).unwrap_or_default();
                rf_app::answer_drag(ui, window, &e);
                actions
            }
            pf::Event::DragEnded { action, .. } => {
                println!("drag out of the window ended: {action:?}");
                Vec::new()
            }
            pf::Event::Focused { focused, .. } => {
                access.set_window(title, focused);
                Vec::new()
            }
            _ => Vec::new(),
        };
        for a in actions {
            if tool_panel::action(ui, dock, &a) {
                continue;
            }
            // View > Edit Layout: the layout editor on or off (Ctrl+Shift+E does the same)
            if &*a.name == "view.edit_layout" && a.event == "click" {
                let editing = rf_app::tools::is_editing(ui);
                rf_app::tools::set_editing(ui, !editing);
                continue;
            }
            if !dock.handle(ui, &a) {
                app.handle(ui, widgets, timeline, scene, &a);
            }
            if std::mem::take(&mut app.show_materials)
                && let Some(panel) = dock.find_panel(ui, "materials")
            {
                let _ = dock.activate(ui, panel);
            }
        }
        for e in timeline.take_events() {
            app.timeline_event(ui, scene, e);
        }
        // copy, cut and paste in text fields
        clipboard.serve(window, ui);
        // "Copy value" and "Paste value" of the Properties panel
        if let Some(text) = app.copy.take() {
            window.set_clipboard(&text);
        }
        if std::mem::take(&mut app.want_paste) {
            window.request_clipboard();
        }
        if app.quit {
            return Flow::Exit;
        }
        Flow::Continue
    }

    fn frame(&mut self, _: &mut pf::Platform) -> Flow {
        let Some(r) = &mut self.0 else { return Flow::Continue };
        let Running { renderer, window, access, ui, clipboard, widgets, timeline, scene, app, dock, clock, force, last_cursor, auto_close, started, .. } = &mut **r;
        // answers of file dialogs and notifications, files that arrived,
        // finished edits for the undo stack, the panels
        app.dialogs(ui);
        app.frame(ui, widgets, timeline, scene);
        // region: lock-pointer
        // fly mode locks the pointer: the mouse looks around
        if let Some(lock) = app.want_lock.take() {
            let locked = window.set_pointer_lock(lock);
            if lock && !locked {
                app.with_view(ui, app.fly, |v, cx| v.stop_flying(cx));
                for a in ui.take_actions() {
                    app.handle(ui, widgets, timeline, scene, &a);
                }
            }
        }
        // endregion
        // what a screen reader asked for, as if the user did it
        // (its copy, cut and paste go through the window's clipboard)
        let asked = access.actions(ui);
        let asked = rf_app::clipboard_actions(ui, asked);
        clipboard.serve(window, ui);
        for a in widgets.handle_all(ui, asked) {
            if !timeline.handle(ui, widgets, scene, &a) && !dock.handle(ui, &a) {
                app.handle(ui, widgets, timeline, scene, &a);
            }
        }
        if auto_close.is_some_and(|d| started.elapsed() >= d) {
            return Flow::Exit;
        }
        // All input of this turn is in. May the window draw now? If a
        // frame is still on its way to the screen, the display's next
        // frame event wakes the loop, and what came meanwhile is in that
        // frame. The UI clock is at the time the frame will be shown.
        if !clock.begin(window, renderer, ui) {
            return Flow::Continue;
        }
        // render only when the picture would change (idle = no work)
        let (pw, ph) = window.physical_size();
        let scale = window.scale();
        // 3D views that changed (size, frame, camera) are drawn again (on
        // the render thread when there is one: `Renderer::targets`); the
        // hover highlight is picked on the GPU when it can read pixels back
        let mut targets = renderer.targets();
        let picking = targets.as_mut().is_some_and(|gpu| app.views.pick(ui, scale, gpu));
        let views_changed = app.views.update(ui, scale, targets.as_mut()) || picking;
        // Attach into the panel, a hidden panel goes, the menu's check marks
        tool_panel::frame(ui, dock);
        // the check mark of View > Edit Layout follows the editor
        let editing = rf_app::tools::is_editing(ui);
        if let Some(item) = ui.find("edit-layout")
            && check::checked(ui, item) != editing
        {
            let _ = check::set_checked(ui, item, editing);
        }
        let changed = ui.needs_render(pw as f32 / scale, ph as f32 / scale);
        // after the update: new dock areas start to grow in, popups and
        // tooltips find their place
        let widgets_changed = widgets.frame(ui);
        // Edit > Undo and Redo follow the history
        app.history.frame(ui);
        // waveforms, film strips and curves are made for the zoom and the size
        // (and the view scrolls while keys or the playhead are dragged past its edge)
        let timeline_changed = timeline.frame(ui, widgets, scene);
        for e in timeline.take_events() {
            app.timeline_event(ui, scene, e);
        }
        let dirty = dock.frame(ui) || widgets_changed || timeline_changed || changed || views_changed || *force;
        rf_app::update_access(access, window, ui, dirty);
        if !dirty {
            clock.end(window, renderer, ui, false);
            return Flow::Continue;
        }
        *force = false;
        let t = Instant::now();
        if let Err(e) = renderer.draw(ui, window, pw, ph, scale) {
            warn(&format!("render failed: {e}"));
        }
        if rf_util::env::on("RF_VERBOSE") {
            let st = ui.stats();
            println!("frame {pw}x{ph} @{scale} ({}): layout {} us (relayout {}), frame total {} us", renderer.name(), st.layout_micros, st.relayout, t.elapsed().as_micros());
        }
        // the frame is out: while something animates, the next one is
        // asked of the display
        clock.end(window, renderer, ui, true);
        *force |= renderer.take_skipped();
        // the views were made by this frame's layout: one more frame draws them
        if app.views.waiting(ui) {
            window.request_redraw();
        }
        // the input method is on only while the focus takes text, and its
        // candidate window sits at the caret
        if ui.take_ime_reset() {
            window.reset_ime();
        }
        window.set_ime_allowed(ui.takes_text());
        if let Some(r) = ui.ime_area() {
            window.set_ime_cursor_area(r.x, r.y, r.width, r.height);
        }
        let cursor = cursor_icon(ui);
        if cursor != *last_cursor {
            window.set_cursor(cursor);
            *last_cursor = cursor;
        }
        for w in ui.take_warnings() {
            warn(&format!("warning: {w}"));
        }
        Flow::Continue
    }

    fn exit(&mut self, _: &mut pf::Platform) {
        if let Some(r) = &self.0
            && rf_util::env::on("RF_VERBOSE")
        {
            println!("panel layout: {}", r.dock.save(&r.ui));
        }
    }
}

struct App {
    theme: &'static str,
    lang: &'static str,
    /// File > Quit was chosen.
    quit: bool,
    /// The scene, the selection and the mode: shared with the 3D views.
    doc: doc::Shared,
    views: views::Views,
    panels: panels::Panels,
    /// Files being opened.
    loader: files::Loader,
    /// The active animation in the timeline.
    anim: anim::Anim,
    /// The Materials panel.
    materials: materials::Materials,
    /// Where the pointer is in the window.
    pointer: (f32, f32),
    /// The view that menu commands go to (the last one clicked).
    active_view: Option<NodeId>,
    /// The scale of the pinch of two fingers on a 3D view, as far as the
    /// view zoomed already (`view.pinch`).
    pinch_scale: f32,
    /// Which views are shown, and where (View > Layout, Ctrl+Space).
    layouts: layouts::Layouts,
    /// The view in fly mode, and a pointer lock to ask the window for.
    fly: Option<NodeId>,
    want_lock: Option<bool>,
    /// While the animation plays: when it started and from which frame.
    playing: Option<(Instant, f64)>,
    /// Play the range again and again.
    looping: bool,
    /// Playback speed (1: real time).
    speed: f64,
    /// Moves, turns and scales put keys at the current frame.
    autokey: bool,
    /// The animation bar as last shown: the names and the active one.
    anim_bar: (Vec<String>, Option<usize>, (f32, f32), f32),
    /// Set by "Edit in Materials": the main loop shows the Materials tab.
    show_materials: bool,
    /// Undo and redo: document edits and timeline edits.
    history: history::History,
    /// Text to put on the clipboard ("Copy value" in the Properties panel).
    copy: Option<String>,
    /// The field "Paste value" was chosen for: it gets the clipboard text when it arrives.
    paste_into: Option<String>,
    want_paste: bool,
    /// The frame on show.
    playhead: f64,
    /// File > Open…, Save and Export (None in tests: no system services).
    files: Option<files::Dialogs>,
}

/// A warning for the user's log: stderr, or the browser's console.
fn warn(text: &str) {
    #[cfg(target_arch = "wasm32")]
    rf_platform::web::log(1, text);
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!("{text}");
}

/// A note for the user's log: stdout, or the browser's console.
fn note(text: &str) {
    #[cfg(target_arch = "wasm32")]
    rf_platform::web::log(0, text);
    #[cfg(not(target_arch = "wasm32"))]
    println!("{text}");
}

/// Lock the document. A panic in another holder does not take it down.
fn lock(doc: &doc::Shared) -> std::sync::MutexGuard<'_, doc::Doc> {
    doc.lock().unwrap_or_else(|e| e.into_inner())
}

impl App {
    /// The app for a loaded modeler (dark, English) that shows `doc`.
    fn new(ui: &mut Ui, widgets: &mut Widgets, timeline: &mut TimelineView, scene: &mut Timeline, doc: doc::Shared) -> App {
        let panels = panels::Panels::new(ui, widgets);
        let materials = materials::Materials::new(ui, widgets);
        // the timeline shows the active animation of the scene
        let anim = anim::Anim::new(ui, widgets, timeline, scene, &lock(&doc));
        let history = history::History::new(ui);
        let active_view = ui.find("view-persp");
        let mut app = App {
            theme: "dark",
            lang: "en",
            quit: false,
            doc,
            views: views::Views::new(),
            panels,
            loader: files::Loader::default(),
            anim,
            materials,
            looping: true,
            speed: 1.0,
            autokey: false,
            anim_bar: (Vec::new(), None, (0.0, 0.0), 0.0),
            show_materials: false,
            pointer: (0.0, 0.0),
            active_view,
            pinch_scale: 1.0,
            layouts: layouts::Layouts::default(),
            fly: None,
            want_lock: None,
            playing: None,
            copy: None,
            paste_into: None,
            want_paste: false,
            playhead: 0.0,
            history,
            files: None,
        };
        app.frame_changed(ui, scene, scene.playhead);
        app.sync(ui, widgets);
        app.apply_layout(ui);
        app
    }

    /// Show `self.layouts`: the grid, the views, the dropdowns and the menu's
    /// check marks. The active view is always one that is shown.
    fn apply_layout(&mut self, ui: &mut Ui) {
        let shown = layouts::apply(ui, &self.layouts);
        if self.active_view.is_none_or(|v| !shown.contains(&v))
            && let Some(&first) = shown.first()
        {
            self.active_view = Some(first);
            select_one(ui, "view", "active", first);
        }
        // each dropdown says which view it belongs to
        for (id, ty) in layouts::VIEW_IDS.iter().zip(layouts::VIEW_TYPES) {
            let Some(view) = ui.find(id) else { continue };
            for n in ui.find_by_class("view-type") {
                if ui.context().tree().is_ancestor(view, n) && select::value(ui, n) != ty {
                    let _ = select::set_value(ui, n, ty);
                }
            }
        }
        for l in layouts::Layout::ALL {
            if let Some(item) = ui.find(&format!("layout-{}", l.name()))
                && check::checked(ui, item) != (l == self.layouts.layout)
            {
                let _ = check::set_checked(ui, item, l == self.layouts.layout);
            }
        }
    }

    fn set_layout(&mut self, ui: &mut Ui, layout: layouts::Layout) {
        let active = self.active_view.and_then(|n| App::view_index(ui, n)).unwrap_or(3);
        self.layouts.set(layout, active);
        self.apply_layout(ui);
    }

    /// The index of a view node in `layouts::VIEW_IDS`.
    fn view_index(ui: &Ui, node: NodeId) -> Option<usize> {
        layouts::VIEW_IDS.iter().position(|id| ui.find(id) == Some(node))
    }

    /// Ctrl+Space over a 3D view (or, with none under the pointer, the
    /// active view): maximize it, or bring the layout from before back.
    /// False when nothing was done: the pointer is not over a view and
    /// `only_over` is set.
    fn toggle_maximize_view(&mut self, ui: &mut Ui, only_over: bool) -> bool {
        let node = self.view_at(ui).or(if only_over { None } else { self.active_view });
        let Some(view) = node.and_then(|n| App::view_index(ui, n)) else { return false };
        self.layouts.toggle_maximize(view);
        // the view that fills the area is the active one
        self.active_view = node;
        self.apply_layout(ui);
        if let Some(n) = node {
            select_one(ui, "view", "active", n);
        }
        true
    }

    // region: view-under-pointer
    /// The 3D view under the pointer.
    fn view_at(&self, ui: &Ui) -> Option<NodeId> {
        let (x, y) = self.pointer;
        views::Views::shown(ui).into_iter().find(|&n| ui.screen_rect(n).is_some_and(|r| x >= r.x && y >= r.y && x < r.x + r.width && y < r.y + r.height))
    }

    /// Run `f` on a view's widget: `node`, else the view under the
    /// pointer, else the active view.
    fn with_view<R>(&self, ui: &mut Ui, node: Option<NodeId>, f: impl FnOnce(&mut Viewport, &mut renderfi::WidgetCx) -> R) -> Option<R> {
        let node = node.or_else(|| self.view_at(ui)).or(self.active_view)?;
        ui.with_native::<Viewport, _>(node, f)
    }

    /// A key for the 3D view under the pointer (or the view in fly mode).
    /// True when the view used it.
    fn view_key(&mut self, ui: &mut Ui, key: &renderfi::Key, mods: renderfi::Modifiers, pressed: bool) -> bool {
        let Some(node) = self.fly.or_else(|| self.view_at(ui)) else { return false };
        ui.with_native::<Viewport, _>(node, |v, cx| v.key(cx, key, mods, pressed)).unwrap_or(false)
    }
    // endregion

    /// Answers of the file dialogs and notifications.
    fn dialogs(&mut self, ui: &mut Ui) {
        if let Some(f) = &mut self.files {
            f.events(ui, &mut lock(&self.doc), &mut self.loader);
        }
    }

    /// Once per turn of the loop: loaded files, undo steps, panels.
    fn frame(&mut self, ui: &mut Ui, widgets: &mut Widgets, timeline: &mut TimelineView, scene: &mut Timeline) {
        let done = self.loader.frame(ui, &mut lock(&self.doc));
        for loaded in done {
            match loaded {
                files::Loaded::Opened { path, textured } => {
                    note(&format!("opened {}", path.display()));
                    // pictures show in the Material mode: views in Solid switch to it
                    if textured {
                        for view in views::Views::nodes(ui) {
                            let solid = ui.get(view, "shading").ok().and_then(|v| v.as_str().map(|s| s == "solid")).unwrap_or(false);
                            if solid {
                                let material = shading::Shading::Material.name();
                                let _ = ui.set(view, "shading", material);
                                // the view's dropdown says so
                                for n in ui.find_by_class("view-shading") {
                                    if ui.context().tree().is_ancestor(view, n) {
                                        let _ = select::set_value(ui, n, material);
                                    }
                                }
                            }
                        }
                    }
                    // every view shows the whole scene
                    for view in views::Views::nodes(ui) {
                        ui.with_native::<Viewport, _>(view, |v, cx| v.frame_all(cx));
                    }
                    // the timeline starts at the first frame of the new animation
                    self.anim.sync(ui, widgets, timeline, scene, &lock(&self.doc));
                    self.show_frame(ui, widgets, timeline, scene, scene.work_area.0);
                }
                files::Loaded::Image(path) => note(&format!("image {}", path.display())),
                files::Loaded::Failed(why) => warn(&format!("cannot open {why}")),
            }
        }
        self.sync_anim(ui, widgets, timeline, scene);
        self.sync(ui, widgets);
    }

    /// The timeline and the animation bar follow the document.
    fn sync_anim(&mut self, ui: &mut Ui, widgets: &mut Widgets, timeline: &mut TimelineView, scene: &mut Timeline) {
        let doc = lock(&self.doc);
        self.anim.sync(ui, widgets, timeline, scene, &doc);
        let names: Vec<String> = doc.scene().animations.iter().map(|a| a.name.clone()).collect();
        let active = doc.scene().active_animation;
        let range = doc.scene().active_animation().map_or((0.0, 0.0), |a| a.range);
        let fps = doc.scene().fps;
        drop(doc);
        // a new frame rate: the playhead moved to the same second, and playing goes on from there
        if fps != self.anim_bar.3 && self.anim_bar.3 > 0.0 {
            if self.playing.is_some() {
                self.playing = Some((Instant::now(), scene.playhead));
            }
            self.frame_changed(ui, scene, scene.playhead);
        }
        if (&names, active, range, fps) == (&self.anim_bar.0, self.anim_bar.1, self.anim_bar.2, self.anim_bar.3) {
            return;
        }
        if let Some(select) = ui.find("anim-select") {
            if names != self.anim_bar.0 {
                for o in rf_widgets::select::options(ui, select) {
                    let _ = ui.destroy(o);
                }
                for (i, name) in names.iter().enumerate() {
                    if let Ok(option) = rf_widgets::tree::add(ui, select, usize::MAX, "option", "") {
                        let _ = ui.set(option, "value", i.to_string());
                        let _ = ui.set(option, atoms::TEXT, name.as_str());
                    }
                }
            }
            let _ = select::set_value(ui, select, &active.map_or(String::new(), |i| i.to_string()));
        }
        if let Some(n) = ui.find("anim-name") {
            let name = active.and_then(|i| names.get(i)).cloned().unwrap_or_default();
            let _ = ui.set(n, atoms::TEXT, name);
        }
        self.show_fps(ui, fps);
        let fps = f64::from(fps);
        for (id, v) in [("anim-from", range.0), ("anim-to", range.1)] {
            if let Some(n) = ui.find(id) {
                let _ = number::set_value(ui, n, (f64::from(v) * fps).round());
            }
        }
        if let Some(n) = ui.find("frame") {
            let _ = ui.set(n, "max", scene.end);
        }
        self.anim_bar = (names, active, range, fps as f32);
    }

    /// Change the frame rate (one undo step). Key times are in seconds, so
    /// they stay: the animation plays as fast as before and only the
    /// frame numbers change.
    fn set_fps(&mut self, fps: f32) {
        let fps = fps.clamp(1.0, 240.0);
        let mut d = lock(&self.doc);
        if d.scene().fps != fps {
            d.edit("undo.frame-rate", |d| d.state.scene.fps = fps);
        }
    }

    /// The frame rate select and number field show `fps`.
    fn show_fps(&self, ui: &mut Ui, fps: f32) {
        if let Some(n) = ui.find("anim-fps-value") {
            let _ = number::set_value(ui, n, f64::from(fps));
        }
        if let Some(n) = ui.find("anim-fps") {
            let preset = rf_widgets::select::options(ui, n).into_iter().find_map(|o| {
                let v = ui.get(o, "value").ok().and_then(|v| v.as_str().map(str::to_string))?;
                (v.parse::<f32>() == Ok(fps)).then_some(v)
            });
            let _ = select::set_value(ui, n, preset.as_deref().unwrap_or("custom"));
        }
    }

    // region: app-sync
    /// Finished edits go to the undo stack, and the panels show the document.
    fn sync(&mut self, ui: &mut Ui, widgets: &mut Widgets) {
        self.autokey_steps();
        self.history.take_doc_steps(&self.doc);
        let mut doc = lock(&self.doc);
        self.materials.sync(ui, widgets, &doc);
        if self.panels.sync(ui, widgets, &doc) {
            doc.trim_caches();
        }
    }

    /// Auto Key: a finished move, turn or scale puts keys at the current
    /// frame on the selected objects (its own undo step, after the move).
    fn autokey_steps(&mut self) {
        if !self.autokey {
            return;
        }
        let mut doc = lock(&self.doc);
        let moved = doc.outbox.iter().any(|s| matches!(s.label, "undo.move" | "undo.rotate" | "undo.scale" | "undo.transform"));
        if moved && doc.state.mode == doc::Mode::Object {
            let frame = self.playhead;
            anim::insert_keys(&mut doc, frame);
        }
    }
    // endregion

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
        self.frame_changed(ui, scene, scene.playhead);
    }

    /// The playhead is at `frame` now: the Frame field follows, and the
    /// animated properties take their values for this frame.
    fn frame_changed(&mut self, ui: &mut Ui, _scene: &Timeline, frame: f64) {
        self.playhead = frame;
        self.anim.apply(frame, &mut lock(&self.doc));
        if let Some(field) = ui.find("frame") {
            let _ = number::set_value(ui, field, frame.round());
        }
    }

    /// Play or pause.
    fn toggle_play(&mut self, ui: &mut Ui, widgets: &Widgets, timeline: &mut TimelineView, scene: &mut Timeline) {
        self.playing = match self.playing {
            Some(_) => None,
            None => {
                // from the start when the playhead is outside the range
                let (first, last) = scene.work_area;
                let from = if scene.playhead >= last || scene.playhead < first { first } else { scene.playhead };
                self.show_frame(ui, widgets, timeline, scene, from);
                Some((Instant::now(), from))
            }
        };
        self.show_playing(ui);
    }

    /// The Play button says Play or Pause.
    fn show_playing(&self, ui: &mut Ui) {
        if let Some(button) = ui.find("anim-play") {
            let _ = ui.set_class(button, "active", self.playing.is_some());
            if let Some(text) = rf_widgets::tree::children(ui, button).first().copied() {
                let key = if self.playing.is_some() { "anim.pause" } else { "anim.play" };
                let _ = ui.set(text, "text-key", key);
            }
        }
    }

    /// While playing: the frame for the time now, at the playback speed,
    /// on the wall clock (frames are skipped when drawing is slow). The
    /// range loops, or playback stops at its end.
    fn play(&mut self, ui: &mut Ui, widgets: &Widgets, timeline: &mut TimelineView, scene: &mut Timeline) {
        let Some((started, from)) = self.playing else { return };
        let (first, last) = scene.work_area;
        let mut frame = from + started.elapsed().as_secs_f64() * scene.fps * self.speed;
        if frame > last {
            if self.looping && last > first {
                frame = first + (frame - first) % (last - first);
            } else {
                frame = last;
                self.playing = None;
                self.show_playing(ui);
            }
        }
        if frame != scene.playhead {
            self.show_frame(ui, widgets, timeline, scene, frame);
        }
    }

    /// The user did something in the timeline (it changed `scene` itself).
    fn timeline_event(&mut self, ui: &mut Ui, scene: &Timeline, e: timeline::Event) {
        // every timeline edit is undoable
        self.history.timeline_event(&e);
        match e {
            timeline::Event::Playhead(frame) => self.frame_changed(ui, scene, frame),
            timeline::Event::ViewChanged | timeline::Event::SelectionChanged => {}
            timeline::Event::ValueChanged { track, property } => self.anim.value_changed(track, property),
            // keys changed: into the document, and the objects follow at once
            timeline::Event::Edit(_) => {
                self.anim.write_back(scene, &mut lock(&self.doc));
                self.frame_changed(ui, scene, scene.playhead);
            }
            _ => {}
        }
    }

    /// App logic: what the named actions from the markup and from the
    /// 3D views do.
    fn handle(&mut self, ui: &mut Ui, widgets: &mut Widgets, timeline: &mut TimelineView, scene: &mut Timeline, a: &Action) {
        self.action(ui, widgets, timeline, scene, a);
        // what the action changed: undo steps, panels
        self.sync(ui, widgets);
    }

    fn action(&mut self, ui: &mut Ui, widgets: &mut Widgets, timeline: &mut TimelineView, scene: &mut Timeline, a: &Action) {
        let name = &*a.name;
        // Edit > Undo and Redo
        let doc = self.doc.clone();
        let mut parts = history::Parts { ui, widgets, timeline, scene, doc: &doc };
        if self.history.action(&mut parts, a) {
            // a document step put back another animation: the timeline shows
            // it; a timeline step changed the timeline: into the document
            self.anim.after_undo(parts.ui, parts.widgets, parts.timeline, parts.scene, &mut lock(&self.doc));
            let frame = parts.scene.playhead;
            self.anim.apply(frame, &mut lock(&self.doc));
            return;
        }
        let history::Parts { ui, widgets, timeline, scene, .. } = parts;
        if name == "anim.frame" && a.event == "change" {
            // the Frame field: the timeline shows the same frame
            let frame = number::value(ui, a.node);
            self.show_frame(ui, widgets, timeline, scene, frame);
            return;
        }
        if name.starts_with("anim.") && self.animation(ui, widgets, timeline, scene, a) {
            return;
        }
        if name.starts_with("mat.") {
            let mut doc = lock(&self.doc);
            self.materials.action(ui, widgets, &mut doc, &mut self.loader, self.files.as_mut(), a);
            return;
        }
        if name.starts_with("outliner.") {
            self.outliner(ui, widgets, a);
            return;
        }
        if name == "props.material" && a.event == "change" {
            self.panels.material_picked(ui, &mut lock(&self.doc), a);
            return;
        }
        if name == "props.edit-material" {
            let doc = lock(&self.doc);
            let m = doc.scene().active().and_then(|id| doc.scene().get(id)?.material);
            drop(doc);
            if let Some(m) = m {
                self.materials.show(m);
            }
            self.show_materials = true;
            return;
        }
        if name == "props" {
            self.properties(ui, widgets);
            return;
        }
        // two fingers on a touch screen over a 3D view (its on-pinch): it
        // zooms by the change of the scale since the last step, as with a
        // pinch on a touchpad
        if name == "view.pinch" {
            match a.event {
                "pinch-start" => self.pinch_scale = 1.0,
                "pinch" => {
                    let total = a.payload.as_f32().unwrap_or(1.0);
                    let delta = if self.pinch_scale > 0.0 { total / self.pinch_scale - 1.0 } else { 0.0 };
                    self.pinch_scale = total;
                    self.with_view(ui, Some(a.node), |v, cx| v.pinch(cx, delta));
                }
                _ => {}
            }
            return;
        }
        // what a 3D view sent
        if a.event == "emit" {
            match name {
                "view.focus" => {
                    self.active_view = Some(a.node);
                    select_one(ui, "view", "active", a.node);
                }
                // a view changed its shading (keys, the pie): its dropdown follows
                "view.shading" => {
                    let value = a.payload.as_str().unwrap_or_default().to_string();
                    for n in ui.find_by_class("view-shading") {
                        if ui.context().tree().is_ancestor(a.node, n) && select::value(ui, n) != value {
                            let _ = select::set_value(ui, n, &value);
                        }
                    }
                }
                // I in object mode
                "anim.key" => {
                    let frame = self.playhead;
                    anim::insert_keys(&mut lock(&self.doc), frame);
                }
                "view.menu" => {
                    if let Some(menu) = ui.find("view-menu") {
                        widgets.open_context_menu(ui, menu, self.pointer.0, self.pointer.1).expect("context menu");
                    }
                }
                // region: fly-action
                "view.fly" => {
                    let on = a.payload.as_str() == Some("on");
                    self.fly = on.then_some(a.node);
                    self.want_lock = Some(on);
                }
                // endregion
                _ => {}
            }
            return;
        }
        // the layout: the select of the panel, the View menu, Ctrl+Space
        if name == "view.layout" && a.event == "change" {
            if let Some(l) = layouts::Layout::from_name(&select::value(ui, a.node)) {
                self.set_layout(ui, l);
            }
            return;
        }
        if let Some(l) = name.strip_prefix("view.layout.").and_then(layouts::Layout::from_name) {
            if a.event == "click" {
                self.set_layout(ui, l);
            }
            return;
        }
        if name == "view.maximize" && a.event == "click" {
            self.toggle_maximize_view(ui, false);
            return;
        }
        // the type dropdown of a view: that view takes the place
        if name == "view.type" && a.event == "change" {
            let wanted = layouts::VIEW_TYPES.iter().position(|t| *t == select::value(ui, a.node));
            let from = views::Views::nodes(ui).into_iter().find(|&v| ui.context().tree().is_ancestor(v, a.node)).and_then(|v| App::view_index(ui, v));
            if let (Some(from), Some(wanted)) = (from, wanted) {
                self.layouts.pick(from, wanted);
                self.apply_layout(ui);
            }
            return;
        }
        // the dropdown of a view: the view it is in gets the mode
        if name == "view.shading" && a.event == "change" {
            let value = select::value(ui, a.node);
            if let Some(view) = views::Views::nodes(ui).into_iter().find(|&v| ui.context().tree().is_ancestor(v, a.node)) {
                let _ = ui.set(view, "shading", value);
            }
            return;
        }
        // the header: mode, tool, pivot, orientation, snapping
        if panels::header(ui, &mut lock(&self.doc), a) {
            return;
        }
        if a.event == "change" {
            self.changed(ui, a);
            return;
        }
        if a.event != "click" {
            return;
        }
        let edit_mode = lock(&self.doc).state.mode == doc::Mode::Edit;
        let key = |c: char, ctrl: bool, shift: bool, alt: bool| (renderfi::Key::Char(c), renderfi::Modifiers { ctrl, shift, alt, ..Default::default() });
        // menu items that are keys of the active view
        let view_key = match name {
            "view.front" => Some(key('1', false, false, true)),
            "view.right" => Some(key('3', false, false, true)),
            "view.top" => Some(key('7', false, false, true)),
            "view.ortho" => Some(key('5', false, false, true)),
            "view.fly" => Some(key('f', false, true, false)),
            "mesh.loop-cut" => Some(key('r', true, false, false)),
            "object.duplicate" => Some(key('d', false, true, false)),
            "object.delete" => Some(key('x', false, false, false)),
            _ => None,
        };
        if let Some((k, mods)) = view_key {
            self.with_view(ui, self.active_view, |v, cx| v.key(cx, &k, mods, true));
            for sent in ui.take_actions() {
                self.action(ui, widgets, timeline, scene, &sent);
            }
        } else if name.starts_with("mesh.") || name == "view.focus-selection" || name == "view.frame-all" {
            if edit_mode || !name.starts_with("mesh.") {
                self.with_view(ui, self.active_view, |v, cx| v.command(cx, name));
            }
        } else if let Some(primitive) = name.strip_prefix("add.").and_then(doc::Primitive::from_name) {
            lock(&self.doc).add(primitive);
        } else if name == "object.smooth" {
            let mut d = lock(&self.doc);
            let smooth = !d.is_smooth();
            d.set_smooth(smooth);
        } else if name == "select.all" {
            lock(&self.doc).select_all(true);
        } else if name == "select.none" {
            lock(&self.doc).select_all(false);
        } else if name == "select.invert" {
            lock(&self.doc).invert_selection();
        } else if name == "select.linked" {
            lock(&self.doc).select_linked(None);
        } else if matches!(name, "view.hidden-line" | "view.matcap" | "view.normals") {
            let mut d = lock(&self.doc);
            let set = &mut d.settings;
            match name {
                "view.hidden-line" => set.hidden_line = !set.hidden_line,
                "view.matcap" => set.matcap = !set.matcap,
                _ => set.show_normals = !set.show_normals,
            }
            d.touch();
        } else if name == "file.quit" {
            self.quit = true;
        } else if name == "file.new" {
            lock(&self.doc).edit("undo.new", |d| {
                d.state = doc::Doc::new().state;
            });
        } else if let Some(f) = &mut self.files {
            match name {
                "file.open" => f.open(),
                "file.save" => f.save(),
                "file.export" => f.export(),
                "file.export-gltf" => f.export_gltf(),
                _ => {}
            }
        }
        println!("action: {name}");
    }

    /// The animation bar: which animation, new, duplicate, rename, delete,
    /// playback, the range, keys. True when the action was one of them.
    fn animation(&mut self, ui: &mut Ui, widgets: &mut Widgets, timeline: &mut TimelineView, scene: &mut Timeline, a: &Action) -> bool {
        let name = a.name.strip_prefix("anim.").unwrap_or_default();
        match (name, a.event) {
            ("select", "change") => {
                let index: Option<usize> = select::value(ui, a.node).parse().ok();
                let mut d = lock(&self.doc);
                if index.is_some() && index != d.scene().active_animation {
                    d.edit("undo.animation-select", |d| d.state.scene.active_animation = index);
                }
            }
            ("rename", "change") => {
                let text = ui.get(a.node, atoms::TEXT).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
                let mut d = lock(&self.doc);
                if let Some(i) = d.scene().active_animation.filter(|_| !text.trim().is_empty()) {
                    let unique = d.scene().unique_animation_name(text.trim());
                    if d.scene().animations.get(i).is_some_and(|an| an.name != text.trim()) {
                        d.edit("undo.animation-rename", |d| d.state.scene.animations[i].name = unique);
                    }
                }
            }
            ("new", "click") => {
                lock(&self.doc).edit("undo.animation-new", |d| anim::new_animation(&mut d.state.scene, "Action"));
            }
            ("duplicate", "click") => {
                let mut d = lock(&self.doc);
                if let Some(source) = d.scene().active_animation().cloned() {
                    d.edit("undo.animation-duplicate", |d| {
                        let scene = &mut d.state.scene;
                        let mut copy = source;
                        copy.name = scene.unique_animation_name(&copy.name);
                        scene.animations.push(copy);
                        scene.active_animation = Some(scene.animations.len() - 1);
                    });
                }
            }
            ("delete", "click") => {
                let mut d = lock(&self.doc);
                if let Some(i) = d.scene().active_animation.filter(|&i| i < d.scene().animations.len()) {
                    d.edit("undo.animation-delete", |d| {
                        let scene = &mut d.state.scene;
                        scene.animations.remove(i);
                        scene.active_animation = (!scene.animations.is_empty()).then(|| i.min(scene.animations.len() - 1));
                    });
                }
            }
            ("range", "change") => {
                let fps = f64::from(lock(&self.doc).scene().fps);
                let from = ui.find("anim-from").map_or(0.0, |n| number::value(ui, n));
                let to = ui.find("anim-to").map_or(0.0, |n| number::value(ui, n)).max(from + 1.0);
                let mut d = lock(&self.doc);
                if d.scene().active_animation().is_some() {
                    d.edit("undo.frame-range", |d| {
                        if let Some(an) = d.state.scene.active_animation_mut() {
                            an.range = ((from / fps) as f32, (to / fps) as f32);
                        }
                    });
                }
            }
            ("fps", "change") => {
                // "custom" only says that the number field is in use
                if let Ok(fps) = select::value(ui, a.node).parse::<f32>() {
                    self.set_fps(fps);
                }
            }
            ("fps-value", "change") => self.set_fps(number::value(ui, a.node) as f32),
            ("loop", "change") => self.looping = check::checked(ui, a.node),
            ("autokey", "change") => self.autokey = check::checked(ui, a.node),
            ("speed", "change") => {
                // keep the frame on show while the speed changes
                self.speed = select::value(ui, a.node).parse().unwrap_or(1.0);
                if self.playing.is_some() {
                    self.playing = Some((Instant::now(), scene.playhead));
                }
            }
            ("key", "click") => {
                let frame = self.playhead;
                anim::insert_keys(&mut lock(&self.doc), frame);
            }
            ("play", "click") => self.toggle_play(ui, widgets, timeline, scene),
            ("stop", "click") => {
                self.playing = None;
                self.show_playing(ui);
                self.show_frame(ui, widgets, timeline, scene, scene.work_area.0);
            }
            ("start", "click") => self.show_frame(ui, widgets, timeline, scene, scene.work_area.0),
            ("end", "click") => self.show_frame(ui, widgets, timeline, scene, scene.work_area.1),
            _ => return false,
        }
        // the timeline and the bar show what changed at once
        self.history.take_doc_steps(&self.doc);
        self.sync_anim(ui, widgets, timeline, scene);
        let frame = scene.playhead;
        self.anim.apply(frame, &mut lock(&self.doc));
        true
    }

    /// The outliner (a tree-view) and its search box.
    fn outliner(&mut self, ui: &mut Ui, widgets: &mut Widgets, a: &Action) {
        let tree = modeler::outliner_node(ui);
        let name = a.name.strip_prefix("outliner.").unwrap_or_default();
        match (name, a.event) {
            // the search box filters the tree: matches and their parents show
            ("filter", _) => {
                let text = ui.get(a.node, atoms::TEXT).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
                let _ = ui.set(tree, "filter", text);
            }
            // the tree's selection is the scene's selection
            ("select", _) => self.panels.outliner_select(ui, widgets, &mut lock(&self.doc)),
            // a drop makes a child, a new name, the eye and the lock: the
            // tree only asks; the document changes, each as one undo step
            ("move" | "rename" | "toggle", _) => self.panels.outliner_event(ui, widgets, &mut lock(&self.doc)),
            // files dropped from another app are added to the scene
            // (on the web they are blob: URLs: files.rs)
            ("files", "drop") => {
                let paths: Vec<std::path::PathBuf> = a.payload.as_str().unwrap_or_default().lines().map(std::path::PathBuf::from).collect();
                self.loader.open_all(ui, &paths, true);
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
                let mut d = lock(&self.doc);
                d.set_mode(doc::Mode::Object);
                d.delete_objects();
            }
            _ => {}
        }
    }

    /// The Properties panel (a property-grid) has news: the active object
    /// gets the value, live while a number is dragged and as one undo
    /// step when the drag ends.
    fn properties(&mut self, ui: &mut Ui, widgets: &mut Widgets) {
        let grid = modeler::properties_node(ui);
        for e in widgets.property_events(grid) {
            match e {
                PropertyEvent::Change(c) => self.panels.property_change(widgets, grid, &mut lock(&self.doc), &c),
                PropertyEvent::Copy { text, .. } => self.copy = Some(text),
                PropertyEvent::Paste { field } => {
                    self.paste_into = Some(field);
                    self.want_paste = true;
                }
                PropertyEvent::Browse { field } => println!("property: browse for {field}"),
            }
        }
    }

    /// A widget changed its value that the app has no use for: say so.
    fn changed(&mut self, ui: &mut Ui, a: &Action) {
        let id = ui.get(a.node, atoms::ID).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        println!("change: {} {id}", a.name);
    }
}

/// Give `flag` to `chosen` and take it from every other node with `class`.
fn select_one(ui: &mut Ui, class: &str, flag: &str, chosen: NodeId) {
    for n in ui.find_by_class(class) {
        let _ = ui.set_class(n, flag, n == chosen);
    }
}
