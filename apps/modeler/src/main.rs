//! The markup modeler in a real window: hover, click, scroll, themes, languages.
//!
//!   cargo run --release -p modeler
//!
//! Keys: menu shortcuts (Ctrl+N/O/S/Q, Ctrl+Z, X in a view...) as shown in
//! the menus; T = switch theme, L = switch language, Esc = quit,
//! Ctrl+Space = maximize the panel under the pointer (again: back),
//! R = back to the first panel layout.
//! The outliner is a tree-view: click, Ctrl/Shift+click and the arrow keys
//! select, F2 or a double-click renames, drag rows to move them, type to
//! jump to an item, right-click for its menu; it holds a "Big collection"
//! of 10,000 items. Click tools, buttons, views and keyframes; click section
//! headers to open and close them; scroll the properties with the wheel.
//! Drag a tab to move its panel: onto an edge of an area to split it, onto
//! the middle to add a tab. Drag the bars between areas to resize them.
//! The widgets (rf-widgets): menus in the menu bar, a right-click menu in
//! the views, number fields (drag, click to type), sliders, a color picker,
//! checkboxes, the shading select and tooltips. Chosen menu items and
//! changed values are printed.
//! `RF_LAYOUT=<text>` starts with a saved panel layout; the layout is
//! printed at exit when `RF_VERBOSE` is set.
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
mod views;

use renderfi::{Action, Input, Key, Modifiers, NodeId, PointerButton, Surface, Ui, Value, atoms};
use rf_platform as pf;
use rf_vulkan::{SwapchainTarget, VulkanOptions, VulkanRenderer};
use rf_widgets::dock::Dock;
use rf_widgets::tree_view::TreeEvent;
use rf_widgets::{Widgets, check, color, number, select, slider};
use std::time::Instant;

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

    let mut ui = Ui::new();
    let mut app = App { theme: "dark", lang: "en", quit: false, views: views::Views::new(), drag_last: (0.0, 0.0) };
    modeler::load(&mut ui, app.theme, app.lang);
    // the dock moves and resizes the panels; it gets every action first
    let dock_node = modeler::dock_node(&ui);
    let mut dock = Dock::attach(&mut ui, dock_node).expect("dock");
    let first_layout = dock.save(&ui);
    // the other widgets: menus, fields, popups, tooltips
    let mut widgets = Widgets::new(&mut ui).expect("widgets");
    modeler::fill_outliner(&mut ui, &mut widgets);
    if let Ok(layout) = std::env::var("RF_LAYOUT")
        && let Err(e) = dock.restore(&mut ui, &layout)
    {
        eprintln!("RF_LAYOUT: {e}");
    }

    let mut dirty = true;
    let mut force = true;
    let mut last_cursor = pf::CursorIcon::Default;
    let auto_close = std::env::var("RF_AUTOCLOSE_MS").ok().and_then(|v| v.parse::<u64>().ok());
    let started = Instant::now();

    'run: loop {
        // wake up for running transitions and waiting tooltips; otherwise
        // sleep until an event
        let tooltip = widgets.wake_at().map(|t| std::time::Duration::from_secs_f64((t - ui.now()).max(0.0)));
        let timeout = if ui.is_animating() {
            Some(std::time::Duration::from_millis(4))
        } else {
            [tooltip, auto_close.map(|_| std::time::Duration::from_millis(50))].into_iter().flatten().min()
        };
        let _ = dirty;
        for event in platform.wait_events(timeout) {
            let actions = match event {
                pf::Event::CloseRequested { .. } => break 'run,
                pf::Event::Resized { .. } | pf::Event::RedrawRequested { .. } => {
                    force = true;
                    Vec::new()
                }
                pf::Event::PointerMoved { x, y, .. } => widgets.input(&mut ui, Input::PointerMove { x, y }),
                pf::Event::PointerLeft { .. } => widgets.input(&mut ui, Input::PointerLeave),
                pf::Event::PointerButton { x, y, button, pressed, mods, .. } => {
                    let button = match button {
                        pf::MouseButton::Left => PointerButton::Primary,
                        pf::MouseButton::Right => PointerButton::Secondary,
                        pf::MouseButton::Middle => PointerButton::Middle,
                        pf::MouseButton::Other(n) => PointerButton::Other(n),
                    };
                    widgets.input(&mut ui, if pressed { Input::PointerDown { x, y, button, mods: map_mods(mods) } } else { Input::PointerUp { x, y, button } })
                }
                pf::Event::Wheel { dx, dy, .. } => widgets.input(&mut ui, Input::Wheel { dx, dy }),
                pf::Event::Key { key, pressed, mods, .. } => {
                    // Shift held during a number-field drag makes it fine
                    let mut m = map_mods(mods);
                    if key == pf::Key::Shift {
                        m.shift = pressed;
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
                    // clipboard in text fields
                    if pressed && mods.ctrl && ui.editing().is_some() {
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
                        Some(k) => widgets.input(&mut ui, Input::Key { key: k, pressed, mods: map_mods(mods) }),
                        None => Vec::new(),
                    }
                }
                pf::Event::Text { text, .. } if ui.editing().is_some() => widgets.input(&mut ui, Input::Text(text)),
                pf::Event::ImePreedit { text, .. } => widgets.input(&mut ui, Input::ImePreedit(text)),
                pf::Event::Clipboard { text: Some(text), .. } => ui.insert_text(&text),
                _ => Vec::new(),
            };
            for a in actions {
                if !dock.handle(&mut ui, &a) {
                    app.handle(&mut ui, &mut widgets, &a);
                }
            }
            if app.quit {
                break 'run;
            }
        }
        if let Some(ms) = auto_close
            && started.elapsed().as_millis() as u64 >= ms {
                break;
            }
        // render only when the picture would change (idle = no work)
        let (pw, ph) = window.physical_size();
        let scale = window.scale();
        // the screen's color stripes, for LCD text (it can change with the screen)
        ui.set_subpixel_order(subpixel_order(window.subpixel()));
        // 3D views that changed (size, frame, camera) are drawn again
        let views_changed = app.views.update(&mut ui, scale, renderer.gpu());
        let changed = ui.needs_render(pw as f32 / scale, ph as f32 / scale);
        // after the update: new dock areas start to grow in, popups and
        // tooltips find their place
        let widgets_changed = widgets.frame(&mut ui);
        dirty = dock.frame(&mut ui) || widgets_changed || changed || views_changed || force;
        if !dirty {
            continue;
        }
        force = false;
        let t = Instant::now();
        if let Err(e) = renderer.draw(&mut ui, &mut window, pw, ph, scale) {
            eprintln!("render failed: {e}");
        }
        if std::env::var("RF_VERBOSE").is_ok() {
            let st = ui.stats();
            println!("frame {pw}x{ph} @{scale} ({}): layout {} us (relayout {}), frame total {} us", renderer.name(), st.layout_micros, st.relayout, t.elapsed().as_micros());
        }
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

/// The GPU renderer, or the CPU one as a fallback.
enum Renderer {
    Gpu { gpu: Box<VulkanRenderer>, target: SwapchainTarget },
    Cpu { surface: Option<Surface> },
}

impl Renderer {
    fn new(window: &pf::Window) -> Renderer {
        if std::env::var("RF_RENDERER").as_deref() == Ok("cpu") {
            return Renderer::Cpu { surface: None };
        }
        let gpu = match VulkanRenderer::new(&VulkanOptions::default()) {
            Ok(g) => g,
            Err(e) => {
                eprintln!("Vulkan not available ({e}); using the CPU renderer");
                return Renderer::Cpu { surface: None };
            }
        };
        let mut gpu = Box::new(gpu);
        let target = match window.raw_handle() {
            pf::RawHandle::Wayland { display, surface } => gpu.create_wayland_target(display, surface),
            pf::RawHandle::Xlib { display, window } => gpu.create_xlib_target(display, window as _),
            pf::RawHandle::Headless => return Renderer::Cpu { surface: None },
        };
        match target {
            Ok(target) => Renderer::Gpu { gpu, target },
            Err(e) => {
                eprintln!("no Vulkan surface ({e}); using the CPU renderer");
                Renderer::Cpu { surface: None }
            }
        }
    }

    /// The GPU renderer, for the render targets of the 3D views.
    fn gpu(&mut self) -> Option<&mut VulkanRenderer> {
        match self {
            Renderer::Gpu { gpu, .. } => Some(gpu),
            Renderer::Cpu { .. } => None,
        }
    }

    fn name(&self) -> String {
        match self {
            Renderer::Gpu { gpu, .. } => format!("Vulkan on {}", gpu.device_name()),
            Renderer::Cpu { .. } => "CPU (fatmap)".into(),
        }
    }

    fn draw(&mut self, ui: &mut Ui, window: &mut pf::Window, pw: u32, ph: u32, scale: f32) -> Result<(), String> {
        match self {
            Renderer::Gpu { gpu, target } => {
                ui.set_pixel_scale(scale);
                let (list, fonts) = ui.prepare_frame(pw as f32 / scale, ph as f32 / scale);
                gpu.present(target, list, fonts, pw, ph, scale, 0xFF00_0000).map_err(|e| e.to_string())
            }
            Renderer::Cpu { surface } => {
                if surface.as_ref().is_none_or(|s| s.width() != pw || s.height() != ph) {
                    *surface = Some(Surface::new(pw.max(1), ph.max(1)));
                }
                let s = surface.as_mut().unwrap();
                ui.render_into(s, scale);
                let (pixels, stride) = s.pixels();
                window.present(pixels, pw, ph, stride).map_err(|e| e.to_string())
            }
        }
    }
}

fn subpixel_order(s: pf::Subpixel) -> Option<renderfi::SubpixelOrder> {
    use renderfi::SubpixelOrder as Order;
    match s {
        pf::Subpixel::Unknown | pf::Subpixel::None => None,
        pf::Subpixel::Rgb => Some(Order::Rgb),
        pf::Subpixel::Bgr => Some(Order::Bgr),
        pf::Subpixel::VerticalRgb => Some(Order::VRgb),
        pf::Subpixel::VerticalBgr => Some(Order::VBgr),
    }
}

fn map_mods(m: pf::Modifiers) -> Modifiers {
    Modifiers { shift: m.shift, ctrl: m.ctrl, alt: m.alt, logo: m.logo }
}

fn map_key(k: &pf::Key) -> Option<Key> {
    Some(match k {
        pf::Key::Char(c) => Key::Char(*c),
        pf::Key::Space => Key::Char(' '),
        pf::Key::Enter => Key::Enter,
        pf::Key::Tab => Key::Tab,
        pf::Key::Backspace => Key::Backspace,
        pf::Key::F(n) => Key::F(*n),
        pf::Key::Delete => Key::Delete,
        pf::Key::Escape => Key::Escape,
        pf::Key::Left => Key::Left,
        pf::Key::Right => Key::Right,
        pf::Key::Up => Key::Up,
        pf::Key::Down => Key::Down,
        pf::Key::Home => Key::Home,
        pf::Key::End => Key::End,
        pf::Key::PageUp => Key::PageUp,
        pf::Key::PageDown => Key::PageDown,
        _ => return None,
    })
}

fn cursor_icon(ui: &Ui) -> pf::CursorIcon {
    let name = ui.context().atom_name(ui.cursor()).unwrap_or_default();
    match &*name {
        "pointer" => pf::CursorIcon::Pointer,
        "text" => pf::CursorIcon::Text,
        "move" => pf::CursorIcon::Move,
        "ew-resize" => pf::CursorIcon::ResizeHorizontal,
        "ns-resize" => pf::CursorIcon::ResizeVertical,
        "grab" => pf::CursorIcon::Grab,
        "grabbing" => pf::CursorIcon::Grabbing,
        "not-allowed" => pf::CursorIcon::NotAllowed,
        "crosshair" => pf::CursorIcon::Crosshair,
        _ => pf::CursorIcon::Default,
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
}

impl App {
    fn switch_theme(&mut self, ui: &mut Ui) {
        self.theme = if self.theme == "dark" { "light" } else { "dark" };
        modeler::set_theme(ui, self.theme);
    }

    fn switch_language(&mut self, ui: &mut Ui) {
        self.lang = if self.lang == "en" { "de" } else { "en" };
        let text = std::fs::read_to_string(modeler::dir().join(format!("lang/{}.lang", self.lang))).unwrap();
        ui.set_language_text(self.lang, &text);
    }

    /// App logic: what the named actions from the markup do.
    fn handle(&mut self, ui: &mut Ui, widgets: &mut Widgets, a: &Action) {
        let name = &*a.name;
        if name.starts_with("outliner.") {
            self.outliner(ui, widgets, a);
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
        if let Some(section) = name.strip_prefix("toggle.") {
            if let Some(body) = ui.find(section) {
                let closed = ui.toggle_class(body, "closed").unwrap_or(false);
                // the arrow is the header's first child
                if let Some(arrow) = ui.context().node(a.node).and_then(|n| n.children.first().copied()) {
                    let _ = ui.set(arrow, atoms::TEXT, if closed { "▸" } else { "▾" });
                }
            }
        } else if name.starts_with("tool.") {
            // the same tool can be active in the toolbar and the tool column
            for class in ["tool", "button"] {
                for n in ui.find_by_class(class) {
                    if on_click(ui, n).as_deref().is_some_and(|v| v.starts_with("tool.")) {
                        let _ = ui.set_class(n, "active", on_click(ui, n).as_deref() == Some(name));
                    }
                }
            }
        } else if name == "view.focus" {
            select_one(ui, "view", "active", a.node);
        } else if name == "key.select" {
            select_one(ui, "key", "selected", a.node);
        } else if name == "file.quit" {
            self.quit = true;
        } else if name == "object.smooth" {
            // a menu item with a check mark: flip it
            let _ = check::set_checked(ui, a.node, !check::checked(ui, a.node));
        }
        println!("action: {name}");
    }

    /// The outliner (a tree-view with a TreeModel) and its search box.
    fn outliner(&mut self, ui: &mut Ui, widgets: &mut Widgets, a: &Action) {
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
                // the tree only asks; the app moves the items in its model
                if let Some(TreeEvent::Move(m)) = widgets.tree_event(tree).cloned()
                    && let Some(model) = widgets.tree_model_mut(tree)
                {
                    model.apply_move(&m);
                    println!("outliner: moved {} item(s) {:?}", m.items.len(), m.position);
                }
            }
            ("rename" | "toggle", _) => println!("outliner: {:?}", widgets.tree_event(tree)),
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

    /// A widget changed its value: show what the app would do with it.
    fn changed(&mut self, ui: &mut Ui, a: &Action) {
        let name = &*a.name;
        let id = ui.get(a.node, atoms::ID).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        let value = match name {
            "shading" => format!("{} (option {:?})", select::value(ui, a.node), select::index(ui, a.node)),
            "material.color" => color::to_hex(color::value(ui, a.node)),
            "material.metallic" | "material.roughness" => format!("{:.2}", slider::value(ui, a.node)),
            "snap" | "modifier.bevel" | "modifier.subdivision" => format!("{}", check::checked(ui, a.node)),
            "anim.frame" => {
                // the frame field, the ruler and the playhead show the same frame
                let frame = number::value(ui, a.node);
                self.views.set_frame(frame);
                if let Some(field) = ui.find("frame") {
                    let _ = number::set_value(ui, field, frame);
                }
                if let Some(ruler) = ui.find("ruler") {
                    let _ = ui.set(ruler, "value", frame);
                }
                if let Some(head) = ui.find_by_class("playhead").first() {
                    let _ = ui.set(*head, atoms::LEFT, renderfi::Length::percent(((frame - 1.0) / 249.0 * 100.0) as f32));
                }
                format!("{frame}")
            }
            _ => format!("{}", number::value(ui, a.node)),
        };
        println!("change: {name} {id} = {value}");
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
