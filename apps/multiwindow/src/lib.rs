//! Several windows in one app: a canvas, a tool palette and a popup menu.
//! Each window has its own `Ui` (rf_app::AppWindow); the app moves data
//! between them:
//!
//! - click a swatch in the tools window: the canvas's brush takes its color;
//! - drag a swatch out of the tools window onto the canvas: a card of that
//!   color (an OS drag: it works into other apps too, as text);
//! - drop files or text from other apps on the canvas: one card each;
//! - the tools window shows how many cards the canvas holds;
//! - right-click the canvas: a popup menu (a popup window).
//!
//! Screen readers see one app with a frame per window: one
//! `rf_access::Bridge` for the app, each `AppWindow` gives it its tree.
//!
//! The logic is here so the tests can run it on the headless backend;
//! `main.rs` runs it in real windows.

use renderfi::{Action, Row, Ui, Value, atoms};
use rf_app::AppWindow;
use rf_platform as pf;
use std::time::Duration;

/// The swatches of the tools window: name and color.
pub const COLORS: [(&str, &str); 8] = [
    ("Red", "#e5484d"),
    ("Orange", "#f76b15"),
    ("Yellow", "#ffc53d"),
    ("Green", "#30a46c"),
    ("Teal", "#12a594"),
    ("Blue", "#4a8cff"),
    ("Purple", "#8e4ec6"),
    ("Gray", "#8b8d98"),
];

const CSS: &str = r#"
box { flex-direction: column }
.main, .tools, .menu { width: 100%; height: 100%; background-color: #1d1f24; color: #e8e8ea; font-size: 13; padding: 10; gap: 8 }
.bar { flex-direction: row; gap: 10; align-items: center }
.title { font-size: 15; font-weight: bold }
.muted { color: #9a9ca5 }
.button { padding: 4 10; border-radius: 4; background-color: #33363d; cursor: pointer }
.button:hover { background-color: #41454e }
.canvas { flex-grow: 1; border-radius: 6; background-color: #26282e; padding: 10; gap: 8 }
.canvas:drop-target { background-color: #2c3a52 }
.cards { flex-direction: row; flex-wrap: wrap; gap: 8 }
.card { width: 110; height: 46; border-radius: 6; padding: 6; justify-content: flex-end; color: #ffffff }
.swatches { flex-direction: row; flex-wrap: wrap; gap: 6 }
.swatch { width: 34; height: 34; border-radius: 6; cursor: grab }
.swatch:hover { opacity: 0.85 }
.menu { padding: 4; gap: 2; background-color: #2b2e35; border-radius: 6 }
.item { padding: 4 8; border-radius: 4; cursor: pointer }
.item:hover { background-color: #3d6fd1 }
"#;

const MAIN: &str = r##"
<box class="main">
  <box class="bar">
    <text class="title">Canvas</text>
    <box class="button" on-click="tools.toggle"><text>Tools window</text></box>
    <text class="muted" text={brush}/>
  </box>
  <box id="canvas" class="canvas" on-click="canvas.add" on-press="canvas.press" on-drop="canvas.drop" drop-accept="text files">
    <repeat each={cards} class="cards"><box class="card" background-color={item.color}><text text={item.label}/></box></repeat>
    <text class="muted">Click: a card in the brush color. Drag a swatch here from the tools window, or files and text from other apps. Right-click: menu.</text>
  </box>
  <text class="muted" text={status}/>
</box>"##;

const MENU: &str = r##"
<box class="menu">
  <box class="item" on-click="menu.clear"><text>Clear the canvas</text></box>
  <box class="item" on-click="menu.tools"><text>Tools window</text></box>
</box>"##;

/// The tools window's markup: one swatch per color.
fn tools_markup() -> String {
    let swatches: String = COLORS
        .iter()
        .enumerate()
        .map(|(i, (name, color))| format!(r#"<box id="swatch-{i}" class="swatch" label="{name}" style="background-color: {color}" on-click="swatch.pick" on-drag="swatch.drag"/>"#))
        .collect();
    format!(r##"<box class="tools"><text class="title">Tools</text><box class="swatches">{swatches}</box><text class="muted">Click a swatch for the brush, or drag it to the canvas.</text><text class="muted" text={{count}}/></box>"##)
}

fn new_ui(markup: &str) -> Ui {
    let mut ui = Ui::new();
    ui.set_stylesheet("app", CSS).expect("css");
    let root = ui.load_markup(markup).expect("markup");
    ui.set_root(root).expect("root");
    ui
}

/// A card on the canvas.
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub label: String,
    pub color: String,
}

/// The fields drop in order: the popup before its parent.
pub struct App {
    /// The right-click menu, while open.
    pub menu: Option<AppWindow>,
    pub tools: Option<AppWindow>,
    pub main: AppWindow,
    pub cards: Vec<Card>,
    /// Index in `COLORS`.
    pub brush: usize,
    /// The screen reader bridge of the whole app (off on the headless backend).
    pub access: rf_app::rf_access::Bridge,
}

impl App {
    /// Opens the canvas and the tools window.
    pub fn open(platform: &mut pf::Platform) -> Result<App, pf::Error> {
        let desc = pf::WindowDesc { title: "Canvas".into(), width: 640, height: 420, app_id: "renderfi.multiwindow".into(), fullscreen: cfg!(target_os = "android"), ..Default::default() };
        let main = AppWindow::open(platform, &desc, new_ui(MAIN), None)?;
        let access = rf_app::accessibility(platform, "Multiwindow");
        let mut app = App { main, tools: None, menu: None, cards: Vec::new(), brush: 5, access };
        app.toggle_tools(platform)?;
        app.show();
        Ok(app)
    }

    /// Opens the tools window, or closes it.
    pub fn toggle_tools(&mut self, platform: &mut pf::Platform) -> Result<(), pf::Error> {
        if !self.close_tools() {
            let desc = pf::WindowDesc { title: "Tools".into(), width: 220, height: 200, resizable: false, app_id: "renderfi.multiwindow".into(), fullscreen: cfg!(target_os = "android"), ..Default::default() };
            self.tools = Some(AppWindow::open(platform, &desc, new_ui(&tools_markup()), Some(&self.main.renderer))?);
            self.show();
        }
        Ok(())
    }

    /// Closes the tools window; false if it was not open.
    fn close_tools(&mut self) -> bool {
        let Some(t) = self.tools.take() else { return false };
        t.close_access(&mut self.access);
        true
    }

    fn close_menu(&mut self) {
        if let Some(m) = self.menu.take() {
            m.close_access(&mut self.access);
        }
    }

    /// Both windows show the app's data.
    fn show(&mut self) {
        let rows = self.cards.iter().enumerate().map(|(i, c)| Row::new(i.to_string()).with("label", c.label.as_str()).with("color", c.color.as_str())).collect();
        self.main.ui.set_list("cards", rows);
        let (name, _) = COLORS[self.brush];
        self.main.ui.set_data("brush", format!("Brush: {name}"));
        let n = self.cards.len();
        self.main.ui.set_data("status", format!("{n} card(s)"));
        if let Some(t) = &mut self.tools {
            t.ui.set_data("count", format!("The canvas has {n} card(s)."));
        }
    }

    pub fn pick(&mut self, swatch: usize) {
        self.brush = swatch.min(COLORS.len() - 1);
        self.show();
    }

    pub fn add_card(&mut self, label: &str, color: &str) {
        self.cards.push(Card { label: label.to_string(), color: color.to_string() });
        self.show();
    }

    /// One event of any window. Returns false to quit.
    pub fn event(&mut self, platform: &mut pf::Platform, event: pf::Event) -> bool {
        let id = event.window();
        let is = |w: &Option<AppWindow>| w.as_ref().is_some_and(|w| w.id() == id);
        if let pf::Event::CloseRequested { .. } = event {
            if id == self.main.id() {
                return false;
            }
            if is(&self.tools) {
                self.close_tools();
            }
            if is(&self.menu) {
                self.close_menu();
            }
            return true;
        }
        if let pf::Event::DragEnded { action, .. } = &event {
            println!("drag out of the tools window ended: {action:?}");
        }
        // a swatch dragged out of the tools window becomes a drag to any
        // window or app: its color as text
        if let (pf::Event::PointerMoved { x, y, .. }, Some(t)) = (&event, self.tools.as_mut().filter(|t| t.id() == id))
            && let Some(dragged) = t.ui.dragging()
            && rf_app::outside(&t.window, *x, *y)
        {
            let i = swatch_index(&t.ui, dragged);
            let (_, color) = COLORS[i];
            let icon = swatch_icon(color, t.window.scale());
            rf_app::start_drag_out(&mut t.ui, &mut t.window, pf::MimeData::from_text(color), &[pf::DragAction::Copy], Some(&icon));
            return true;
        }
        let actions = self.windows_mut().find(|w| w.id() == id).map(|w| w.event(&event)).unwrap_or_default();
        self.actions(platform, id, actions)
    }

    /// What a screen reader asked of any window, handled like input.
    /// Returns false to quit.
    pub fn screen_reader(&mut self, platform: &mut pf::Platform) -> bool {
        let ids: Vec<pf::WindowId> = self.windows_mut().map(|w| w.id()).collect();
        for id in ids {
            let access = &mut self.access;
            let Some(w) = [Some(&mut self.main), self.tools.as_mut(), self.menu.as_mut()].into_iter().flatten().find(|w| w.id() == id) else { continue };
            let actions = w.access_actions(access);
            if !self.actions(platform, id, actions) {
                return false;
            }
        }
        true
    }

    fn windows_mut(&mut self) -> impl Iterator<Item = &mut AppWindow> {
        [Some(&mut self.main), self.tools.as_mut(), self.menu.as_mut()].into_iter().flatten()
    }

    /// The actions of window `id`. Returns false to quit.
    fn actions(&mut self, platform: &mut pf::Platform, id: pf::WindowId, actions: Vec<Action>) -> bool {
        if id == self.main.id() {
            return actions.iter().all(|a| self.canvas_action(platform, a));
        }
        if self.tools.as_ref().is_some_and(|t| t.id() == id) {
            for a in actions.iter().filter(|a| a.name.as_ref() == "swatch.pick" && a.event == "click") {
                let i = swatch_index(&self.tools.as_ref().unwrap().ui, a.node);
                self.pick(i);
            }
            return true;
        }
        for a in actions.iter().filter(|a| a.event == "click") {
            match a.name.as_ref() {
                "menu.clear" => {
                    self.cards.clear();
                    self.show();
                }
                "menu.tools" if self.tools.is_none() => {
                    let _ = self.toggle_tools(platform);
                }
                _ => {}
            }
            // a chosen item closes the menu
            self.close_menu();
        }
        true
    }

    /// The canvas window's actions. Returns false to quit.
    fn canvas_action(&mut self, platform: &mut pf::Platform, a: &Action) -> bool {
        match (a.name.as_ref(), a.event) {
            ("tools.toggle", "click") => {
                if let Err(e) = self.toggle_tools(platform) {
                    eprintln!("tools window: {e}");
                }
            }
            ("canvas.add", "click") => {
                let (name, color) = COLORS[self.brush];
                self.add_card(name, color);
            }
            ("canvas.press", "press") if a.button == renderfi::PointerButton::Secondary => self.open_menu(platform, a.x, a.y, true),
            ("canvas.drop", "drop") => self.dropped(a.payload.as_str().unwrap_or_default()),
            _ => {}
        }
        true
    }

    /// A drop on the canvas: a swatch's color, files (one path per line) or text.
    fn dropped(&mut self, payload: &str) {
        let (_, brush) = COLORS[self.brush];
        if let Some((name, color)) = COLORS.iter().find(|(_, c)| *c == payload.trim()) {
            return self.add_card(name, color);
        }
        for line in payload.lines().filter(|l| !l.trim().is_empty()).take(50) {
            let label = std::path::Path::new(line).file_name().map_or(line.into(), |n| n.to_string_lossy());
            self.cards.push(Card { label: label.chars().take(14).collect(), color: brush.to_string() });
        }
        self.show();
    }

    /// The right-click menu: a popup at the pointer that may reach out of
    /// the canvas window. `grab`: a click elsewhere closes it (open it right
    /// after the click).
    pub fn open_menu(&mut self, platform: &mut pf::Platform, x: f32, y: f32, grab: bool) {
        self.close_menu();
        let popup = pf::Popup { parent: self.main.id(), anchor: (x as i32, y as i32, 1, 1), grab };
        let desc = pf::WindowDesc { width: 170, height: 64, popup: Some(popup), ..Default::default() };
        match AppWindow::open(platform, &desc, new_ui(MENU), Some(&self.main.renderer)) {
            Ok(m) => self.menu = Some(m),
            Err(e) => eprintln!("menu: {e}"),
        }
    }

    /// Draws the windows whose picture changed, and gives each window's
    /// tree to the screen reader (nothing while none runs).
    pub fn draw(&mut self) {
        for w in [Some(&mut self.main), self.tools.as_mut(), self.menu.as_mut()].into_iter().flatten() {
            let drew = w.draw();
            w.update_access(&mut self.access, drew);
        }
    }

    /// How long the loop may sleep.
    pub fn timeout(&self) -> Option<Duration> {
        [Some(&self.main), self.tools.as_ref(), self.menu.as_ref()].into_iter().flatten().filter_map(AppWindow::timeout).min()
    }
}

/// Which swatch `node` is (from its id `swatch-N`).
fn swatch_index(ui: &Ui, node: renderfi::NodeId) -> usize {
    match ui.get(node, atoms::ID) {
        Ok(Value::String(id)) => id.strip_prefix("swatch-").and_then(|n| n.parse().ok()).unwrap_or(0),
        _ => 0,
    }
}

/// A square of `color` (#rrggbb) with a light border, 24 logical pixels
/// wide: the drag icon. Drawn at the window's `scale` (icons are in device
/// pixels), so it is sharp and the same size on HiDPI screens.
pub fn swatch_icon(color: &str, scale: f32) -> pf::DragIcon {
    let rgb = u32::from_str_radix(color.trim_start_matches('#'), 16).unwrap_or(0x808080);
    let n = (24.0 * scale).round().max(1.0) as u32;
    let border = scale.round().max(1.0) as u32;
    let edge = |v: u32| v < border || v >= n - border;
    let pixels = (0..n * n).map(|i| if edge(i % n) || edge(i / n) { 0xffff_ffff } else { 0xff00_0000 | rgb }).collect();
    pf::DragIcon { pixels, width: n, height: n, hotspot: (n as i32 / 2, n as i32 / 2) }
}
