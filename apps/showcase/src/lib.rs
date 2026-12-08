//! The showcase: every CSS animation, transition and effect of renderfi,
//! each with its CSS and markup in code editors that apply as you type.
//!
//! The UI is markup and CSS (`assets/showcase.rfml`, `assets/components.rfml`);
//! the demos are files too (`assets/demos`, listed in [`demos::DEMOS`]).
//! This file is the wiring: it opens a demo, puts its CSS into the sheet
//! "demo" and its markup on the stage, and answers a few actions that
//! the demos' markup sends:
//!
//! | action | what it does |
//! |---|---|
//! | `toggle` | toggles the class `on` on the node; the demo's CSS follows it (`.x.on`, `:has(.x.on)`, `.x.on + .y`) |
//! | `pick` | the class `on` on the node and off on its siblings |
//! | `scroll:SELECTOR` | glides the first node that matches in the same copy of the demo into view (`Ui::scroll_into_view`) |
//! | `off:SELECTOR` | takes the class `on` off the first node that matches in the same copy (a close button, `on-dismiss` of a popup; a press on that node itself does not dismiss) |
//! | `replay` | starts the animations of the node's copy of the demo again, from their beginning; the classes that `pick` and `toggle` set stay (a tab keeps its choice) |
//! | `app.replay` | builds the demo again: one-shot animations run again (the Replay button, and the play buttons of such demos) |
//! | `open:ID` | opens another demo (`open:layout/tree`) |
//!
//! The Widgets demos have a few more (toasts, dialogs, context menus), in
//! `widget_demo.rs`, and the demos of the app's parts (forms, drops,
//! languages, the sandbox, the store ...) theirs in `feature_demo.rs`, the
//! Web parity demos theirs in `parity_demo.rs`.
//!
//! The window loop is in `app.rs`; the tests drive the same [`Showcase`]
//! headless.

pub mod app;
mod autofill_demo;
pub mod demos;
mod feature_demo;
mod gesture_demo;
mod math_demo;
mod rich_demo;
mod motion_demo;
mod parity_demo;
mod virtual_demo;
mod own_widget;
mod tree_demo;
mod widget_demo;

use demos::{DEMOS, Demo, GROUPS};
use renderfi::{Action, Input, NodeId, Row, ScrollAlign, ScrollBehavior, ScrollIntoView, Ui};
use rf_widgets::code::{self, CodeEvent, Diagnostic, Pos, Severity};
use rf_widgets::skin::{self, Scheme, Skin};
use rf_widgets::toast::ToastKind;
use rf_widgets::{Widgets, check, radio, select, slider};
use std::collections::{HashMap, VecDeque};
use renderfi::time::Instant;
use std::time::Duration;

// The app's files (assets/), embedded by build.rs (rf-bundle).
include!(concat!(env!("OUT_DIR"), "/assets.rs"));

/// The name of the demo's stylesheet.
pub const DEMO_SHEET: &str = "demo";
/// How long an edit waits for the next key before it applies (seconds).
pub const DEBOUNCE: f64 = 0.3;
/// The window size the tests and pictures use.
pub const SIZE: (f32, f32) = (1280.0, 820.0);
/// The size a demo is checked at, in its own UI (see [`check_demo`]).
const CHECK_SIZE: (f32, f32) = (900.0, 500.0);
/// The media signals the app keeps (the modern/media demo reads them).
pub const MEDIA_SIGNALS: [(&str, &str); 3] = [("compact", "(width < 900px)"), ("portrait", "(orientation: portrait)"), ("touch", "(pointer: coarse)")];
/// A narrow screen (a phone, a narrow window): the list of demos is in a
/// drawer, and Copy CSS and Dark are in that drawer too (with a select
/// for the skin: the switch of the header is too wide).
/// The `@media` rules of showcase.rfml use the same width. It is the
/// width of the window, never the platform: a narrow desktop window and
/// a phone's browser get the same layout.
pub const NARROW: &str = "(max-width: 720px)";
/// The media signal of [`NARROW`] (its value is at `media.showcase.narrow`).
const NARROW_SIGNAL: &str = "showcase.narrow";
/// The nodes that go into the drawer `#nav` on a narrow screen, and the
/// node they go into.
const NARROW_MOVES: [(&str, &str); 4] = [("side", "nav"), ("copycss", "nav-look"), ("dark", "nav-look"), ("glass", "nav-look")];
/// The glass clarity of the choice "Clear" of the Glass control (the
/// skin's default, the Clear look of macOS 26) and of "Tinted".
const GLASS_CLEAR: f32 = 0.7;
const GLASS_TINTED: f32 = 0.0;
/// The Glass control shows "Clear" from this clarity up.
const GLASS_CLEAR_FROM: f32 = 0.35;

/// Something only the window can do. (Copy and paste in the editors need
/// nothing here: the window's `AppWindow` serves the clipboard.)
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// Show or hide the profiler.
    Profiler,
    /// Show or hide the inspector.
    Inspector,
    /// A selection tap of the device (a phone's haptic engine, a Force
    /// Touch trackpad): a switch of the bar changed.
    Haptic,
    /// The zoom of the window's content (1: 100 %), as a browser's
    /// (`rf_app::AppWindow::set_zoom`).
    Zoom(f32),
}

/// Which code editor an edit came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    Css,
    Markup,
}

/// What this build says about a demo's CSS and markup.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Check {
    /// Errors of the stylesheet and of the markup, and the warnings of
    /// styling it. Empty: the build has everything the demo uses.
    pub problems: Vec<String>,
}

impl Check {
    pub fn ok(&self) -> bool {
        self.problems.is_empty()
    }
}

/// The nodes of the app the code works with.
struct Nodes {
    stage: NodeId,
    gate: NodeId,
    css: NodeId,
    markup: NodeId,
}

/// The frame times of the last second, for the line at the top.
#[derive(Default)]
struct Perf {
    frames: VecDeque<Instant>,
    shown_at: Option<Instant>,
    /// The line says [`IDLE_LINE`].
    idle: bool,
    /// The next frame only shows that frames stopped: it is not counted.
    refresh: bool,
}

/// After this long without a frame, the frame rate line says [`IDLE_LINE`].
pub const IDLE: Duration = Duration::from_millis(500);

/// The frame rate line while no frames are drawn: renderfi draws nothing
/// when nothing changes.
pub const IDLE_LINE: &str = "idle (no frames needed)";

/// The UI clock at another speed: it runs `speed` seconds per second.
struct Clock {
    /// The UI time at `real`.
    ui: f64,
    real: Instant,
}

/// The app's state: the open demo, its edited text, the controls.
pub struct Showcase {
    pub widgets: Widgets,
    nodes: Nodes,
    current: usize,
    /// The text in the editors, as last applied.
    css: String,
    markup: String,
    /// An edit waits to be applied until this UI time.
    pending: Option<(Source, f64)>,
    /// The demo was edited since it was opened (see [`Showcase::report`]).
    edited: bool,
    /// Code completion, hover docs, color squares and image previews in
    /// the two editors, from the live registry (rf-complete).
    assist: rf_complete::Assist,
    /// The node that holds the copies of the demo on the stage.
    copies: Option<NodeId>,
    /// How many copies the stage shows (the stress switch).
    count: usize,
    /// The nodes in one copy of the demo.
    nodes_per_copy: usize,
    /// What the build says about each demo with `needs` (by index).
    checks: HashMap<usize, Check>,
    /// The demo shows its gate card.
    gated: bool,
    filter: String,
    speed: f64,
    /// The zoom of the window (`Effect::Zoom`).
    zoom: f32,
    clock: Option<Clock>,
    reduced: bool,
    pub skin: Skin,
    pub scheme: Scheme,
    perf: Perf,
    effects: Vec<Effect>,
    /// Problems of the last apply, shown in the status line.
    problems: Vec<String>,
    /// The data of the tree-views in a demo.
    trees: tree_demo::TreeDemo,
    /// The widgets on the stage that need code (grids, docks, Markdown).
    extras: widget_demo::WidgetDemo,
    /// The Web parity demos' lists, drawer and numbers.
    parity: parity_demo::ParityDemo,
    /// The name of the chosen skin in the switch: a skin's name, or
    /// `platform` (the skin made for the running system).
    skin_choice: String,
    /// How clear the glass of Liquid Glass is (the Glass control).
    glass: f32,
    /// The window is narrow ([`NARROW`]): the list is in the drawer.
    narrow: bool,
    /// The nodes moved into the drawer, with their parent and their place
    /// in it before the move.
    homes: Vec<(NodeId, NodeId, usize)>,
    /// The drawer of the list opened: once it is laid out, the open demo's
    /// row is scrolled into view and takes the focus.
    show_choice: bool,
}

/// The skin with this name: a built-in skin's name, or `platform` (the
/// skin made for the running system, [`Skin::platform`]).
pub fn skin_named(name: &str) -> Option<Skin> {
    match name {
        "platform" => Some(Skin::platform()),
        name => Skin::ALL.into_iter().find(|s| s.name() == name),
    }
}

/// A `Ui` with the showcase's files as its assets, for the window and the tests.
pub fn new_ui(threads: Option<u32>) -> Ui {
    let mut ui = match threads {
        Some(n) => Ui::with_threads(n),
        None => Ui::new(),
    };
    ui.set_assets(files());
    ui
}

/// The app's files: the bundle of `assets/`, then a few files of the
/// repository that demos load (image files of rf-image's tests and a font
/// of the bundled ones). They are not copied into `assets/`, so the
/// repository keeps one copy.
fn files() -> renderfi::ChainAssets {
    renderfi::ChainAssets::new().then(renderfi::BundleAssets::new(ASSETS)).then(RepoFiles)
}

/// See [`files`].
struct RepoFiles;

impl RepoFiles {
    const FILES: &[(&str, &[u8])] = &[
        ("images/anim.gif", include_bytes!("../../../crates/rf-image/tests/data/anim.gif")),
        ("images/anim.png", include_bytes!("../../../crates/rf-image/tests/data/anim.png")),
        ("images/anim.webp", include_bytes!("../../../crates/rf-image/tests/data/anim_lossy.webp")),
        ("images/photo.jpg", include_bytes!("../../../crates/rf-image/tests/data/g444.jpg")),
        ("fonts/mono.ttf", include_bytes!("../../../assets/fonts/NotoSansMono-Regular.ttf")),
    ];
}

impl renderfi::AssetSource for RepoFiles {
    fn read(&self, path: &str) -> Option<std::borrow::Cow<'_, [u8]>> {
        Self::FILES.iter().find(|(p, _)| *p == path).map(|(_, bytes)| std::borrow::Cow::Borrowed(*bytes))
    }

    fn list(&self, dir: &str) -> Vec<String> {
        Self::FILES.iter().map(|(p, _)| p.to_string()).filter(|p| p.starts_with(dir)).collect()
    }
}

/// A text file of the app's assets.
fn asset(ui: &Ui, path: &str) -> String {
    let bytes = ui.read_asset(path).unwrap_or_else(|| panic!("the asset {path} is missing"));
    String::from_utf8(bytes).unwrap_or_else(|_| panic!("{path} is not UTF-8"))
}

/// Load the app into `ui` (its assets set, see [`new_ui`]) and open the
/// first demo.
pub fn load(ui: &mut Ui, skin: Skin, scheme: Scheme) -> Showcase {
    load_named(ui, skin.name(), scheme)
}

/// [`load`] with the skin's name in the switch: a skin's name or
/// `platform`.
pub fn load_named(ui: &mut Ui, skin_name: &str, scheme: Scheme) -> Showcase {
    let skin = skin_named(skin_name).unwrap_or_default();
    let extras = widget_demo::register(ui).expect("widget types");
    // the skin first: the app's rules and the demo's come after it and win
    skin::set(ui, skin).unwrap_or_else(|e| panic!("skin {}: {e:#?}", skin.name()));
    widget_demo::after_skin(ui);
    ui.load_components(&asset(ui, "components.rfml")).unwrap_or_else(|e| panic!("components.rfml: {e:#?}"));
    // (with its file name: the inspector shows showcase.rfml:line)
    let root = ui.load_markup_as(&asset(ui, "showcase.rfml"), "showcase.rfml").unwrap_or_else(|e| panic!("showcase.rfml: {e:#?}"));
    ui.set_root(root).unwrap();
    skin::set_scheme(ui, scheme);
    // the demo's sheet, empty for now: it comes after the app's rules
    ui.set_stylesheet(DEMO_SHEET, "").unwrap();
    // pull a list past its end with a touchpad (the overscroll demo)
    ui.set_scroll_config(renderfi::ScrollConfig { rubber_band: true, ..ui.scroll_config() });
    let find = |ui: &Ui, id: &str| ui.find(id).unwrap_or_else(|| panic!("no node #{id}"));
    let nodes = Nodes { stage: find(ui, "stage"), gate: find(ui, "gate"), css: find(ui, "css-editor"), markup: find(ui, "markup-editor") };
    let widgets = Widgets::new(ui).expect("widgets");
    let skin_choice = if skin_named(skin_name).is_some() { skin_name } else { skin.name() };
    radio::set_value(ui, find(ui, "skin"), skin_choice).expect("skin switch");
    select::set_value(ui, find(ui, "skin-pick"), skin_choice).expect("skin select");
    check::set_checked(ui, find(ui, "dark"), scheme == Scheme::Dark).expect("scheme switch");
    let reduced = ui.reduced_motion();
    check::set_checked(ui, find(ui, "reduced"), reduced).expect("reduced motion switch");
    let mut show = Showcase {
        widgets,
        nodes,
        current: 0,
        css: String::new(),
        markup: String::new(),
        pending: None,
        edited: false,
        assist: rf_complete::Assist::new(),
        copies: None,
        count: 1,
        nodes_per_copy: 0,
        checks: HashMap::new(),
        gated: false,
        filter: String::new(),
        speed: 1.0,
        zoom: 1.0,
        clock: None,
        reduced: false,
        skin,
        scheme,
        perf: Perf::default(),
        effects: Vec::new(),
        problems: Vec::new(),
        trees: tree_demo::TreeDemo::default(),
        extras,
        parity: parity_demo::ParityDemo::default(),
        skin_choice: skin_choice.to_string(),
        glass: GLASS_CLEAR,
        narrow: false,
        homes: Vec::new(),
        show_choice: false,
    };
    show.set_reduced(ui, reduced);
    show.show_glass_control(ui);
    show.assist.attach(ui, show.nodes.css, rf_complete::Language::Css);
    show.assist.attach(ui, show.nodes.markup, rf_complete::Language::Markup);
    // what this build has: the demos that wait for work are checked once
    for (i, d) in DEMOS.iter().enumerate() {
        if d.needs.is_some() {
            let check = check_demo(&asset(ui, &d.css_path()), &asset(ui, &d.markup_path()));
            show.checks.insert(i, check);
        }
    }
    ui.set_data("speed.text", "1.0x");
    ui.set_data("zoom.text", "100%");
    // the controls of the Liquid Glass demo start at the glass's defaults
    // (before its markup binds them)
    for (path, value) in [("lg.angle", -45.0), ("lg.elevation", 45.0), ("lg.size", 72.0)] {
        ui.set_data(path, value);
    }
    ui.set_data("lg.variant", "regular");
    ui.set_data("lg.open", false);
    ui.set_data("lg.compose", false);
    // the round buttons of the Liquid Glass next to iOS demo
    ui.set_data("gr.filter", false);
    // the media signals of the modern/media demo: the web's matchMedia
    for (name, query) in MEDIA_SIGNALS {
        ui.set_media_signal(name, query).expect("a media signal");
    }
    // (the layout follows it after the first update, in `frame`: before
    // it the window has no size yet)
    ui.set_media_signal(NARROW_SIGNAL, NARROW).expect("the narrow signal");
    math_demo::init(ui);
    show.open(ui, 0);
    show
}

/// Try a demo's CSS and markup in a UI of its own, with the widgets and
/// the default skin: the errors of the sheet and of the markup, and the
/// warnings of styling it. (A UI of its own, because the app's UI reports
/// each warning only once.)
pub fn check_demo(css: &str, markup: &str) -> Check {
    let mut ui = Ui::with_threads(1);
    ui.set_assets(files());
    let mut problems = Vec::new();
    let Ok(mut extras) = widget_demo::register(&mut ui) else {
        return Check { problems: vec!["the widgets do not load".into()] };
    };
    if skin::set(&mut ui, Skin::Default).is_err() {
        return Check { problems: vec!["the skin does not load".into()] };
    }
    widget_demo::after_skin(&mut ui);
    if let Err(diags) = ui.set_stylesheet(DEMO_SHEET, css) {
        problems.extend(diags.iter().map(|d| format!("CSS {}: {}", d.pos, d.message)));
    }
    match ui.load_markup(markup) {
        Err(diags) => problems.extend(diags.iter().map(|d| format!("markup {}: {}", d.pos, d.message))),
        Ok(root) => {
            let _ = ui.set_root(root);
            let mut widgets = Widgets::new(&mut ui).ok();
            if let Some(w) = &mut widgets {
                extras.fill(&mut ui, w, root);
            }
            ui.set_time(0.0);
            for t in [0.0, 0.5] {
                ui.set_time(t);
                ui.update(CHECK_SIZE.0, CHECK_SIZE.1);
                if let Some(w) = &mut widgets {
                    w.frame(&mut ui);
                }
                extras.frame(&mut ui);
            }
        }
    }
    problems.extend(ui.take_warnings());
    // a property that another node type has (a tree's `filter`) gives no
    // warning on a box: ask a plain box for each declaration too
    if let Ok(probe) = ui.add(None, "box", "") {
        for (name, value) in declarations(css) {
            if ui.set_style(probe, &format!("{name}: {value}")).is_err() {
                problems.push(format!("CSS: a box does not take '{name}: {value}'"));
            }
        }
    }
    Check { problems }
}

/// The declarations of a stylesheet that a box can take by itself: the
/// innermost `{ ... }` blocks, without custom properties, values with
/// `var()`, and the properties that only some nodes have (`content`) or
/// that the styling pass checks (`transition`, `animation`), `icon`
/// (an `svg` node takes it, a box does not), `src`, and the descriptors of
/// `@counter-style`, `@property` and `@font-face`.
fn declarations(css: &str) -> Vec<(String, String)> {
    let mut text = String::new();
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        text.push_str(&rest[..start]);
        rest = rest[start..].find("*/").map_or("", |end| &rest[start + end + 2..]);
    }
    text.push_str(rest);
    let skip = ["content", "transition", "animation", "icon", "src"];
    let mut out = Vec::new();
    let blocks: Vec<&str> = text.split('{').collect();
    for (i, block) in blocks.iter().enumerate().skip(1) {
        let Some(end) = block.find('}') else { continue };
        // (the descriptors of @counter-style, @property and @font-face are no properties)
        let prelude = blocks[i - 1].rsplit(['}', ';']).next().unwrap_or("").trim();
        if ["@counter-style", "@property", "@font-face"].iter().any(|at| prelude.starts_with(at)) {
            continue;
        }
        // (split where no parenthesis is open: `if(a: 1px; else: 2px)` is one value)
        let mut depth = 0i32;
        for decl in block[..end].split(|c| {
            depth += match c {
                '(' => 1,
                ')' => -1,
                _ => 0,
            };
            c == ';' && depth == 0
        }) {
            let Some((name, value)) = decl.split_once(':') else { continue };
            let (name, value) = (name.trim(), value.trim().trim_end_matches("!important").trim());
            if name.is_empty() || name.starts_with("--") || value.contains("var(") || skip.contains(&name) {
                continue;
            }
            out.push((name.to_string(), value.to_string()));
        }
    }
    out
}

impl Showcase {
    /// The open demo.
    pub fn demo(&self) -> &'static Demo {
        &DEMOS[self.current]
    }

    pub fn current(&self) -> usize {
        self.current
    }

    /// The node that holds the copies of the demo (none while the gate
    /// card shows).
    pub fn copies(&self) -> Option<NodeId> {
        self.copies
    }

    /// The demo shows the card for work that has not landed.
    pub fn is_gated(&self) -> bool {
        self.gated
    }

    /// What the build says about demo `index` (`None`: the demo needs no
    /// work that is still being merged, so it was not checked).
    pub fn check(&self, index: usize) -> Option<&Check> {
        self.checks.get(&index)
    }

    /// The problems of the last apply of the open demo (sheet and markup
    /// errors, styling warnings).
    pub fn problems(&self) -> &[String] {
        &self.problems
    }

    /// The text in the editors, as last applied.
    pub fn css(&self) -> &str {
        &self.css
    }

    /// The name of the skin chosen in the switch: a skin's name or `platform`.
    pub fn skin_choice(&self) -> &str {
        &self.skin_choice
    }

    /// Use another skin (a skin's name or `platform`) and its dark or light
    /// side for the whole app: the chrome, the editors and the demo. Only
    /// the skin's stylesheet changes; nothing is built again. False: no
    /// skin has that name.
    pub fn set_skin(&mut self, ui: &mut Ui, name: &str, scheme: Scheme) -> bool {
        let Some(skin) = skin_named(name) else { return false };
        if skin != self.skin && skin::set(ui, skin).is_err() {
            return false;
        }
        if scheme != self.scheme {
            skin::set_scheme(ui, scheme);
        }
        (self.skin, self.scheme, self.skin_choice) = (skin, scheme, name.to_string());
        if let Some(n) = ui.find("skin") {
            let _ = radio::set_value(ui, n, name);
        }
        if let Some(n) = ui.find("skin-pick") {
            let _ = select::set_value(ui, n, name);
        }
        if let Some(n) = ui.find("dark") {
            let _ = check::set_checked(ui, n, scheme == Scheme::Dark);
        }
        self.show_glass_control(ui);
        true
    }

    /// The Glass control (Clear or Tinted, and a slider) shows only with
    /// the Liquid Glass skin.
    fn show_glass_control(&self, ui: &mut Ui) {
        if let Some(n) = ui.find("glass") {
            let _ = ui.set_class(n, "on", self.skin == Skin::LiquidGlass);
        }
    }

    /// How clear the glass of Liquid Glass is: 0 tinted, 1 clear (the
    /// variable `--rf-glass-clarity` on the root). The Glass control
    /// follows.
    pub fn set_glass(&mut self, ui: &mut Ui, clarity: f32) {
        self.glass = clarity.clamp(0.0, 1.0);
        skin::set_setting(ui, skin::Setting::GlassClarity, self.glass);
        let mode = if self.glass >= GLASS_CLEAR_FROM { "clear" } else { "tinted" };
        if let Some(n) = ui.find("glass-mode") {
            let _ = radio::set_value(ui, n, mode);
        }
        if let Some(n) = ui.find("glass-clarity")
            && (slider::value(ui, n) as f32 - self.glass).abs() > 1e-4
        {
            let _ = slider::set_value(ui, n, self.glass as f64);
        }
    }

    /// How clear the glass is now ([`Showcase::set_glass`]).
    pub fn glass(&self) -> f32 {
        self.glass
    }

    /// Things for the window to do (the clipboard, the profiler).
    pub fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    /// Open demo `index`: its own CSS and markup, in the editors and on the stage.
    pub fn open(&mut self, ui: &mut Ui, index: usize) {
        let index = index.min(DEMOS.len() - 1);
        self.current = index;
        let d = &DEMOS[index];
        self.css = asset(ui, &d.css_path());
        self.markup = asset(ui, &d.markup_path());
        self.pending = None;
        self.edited = false;
        code::set_text(ui, self.nodes.css, &self.css);
        code::set_text(ui, self.nodes.markup, &self.markup);
        ui.set_data("demo.title", d.title);
        ui.set_data("demo.about", d.about);
        self.show_list(ui);
        self.apply(ui, true);
        self.report(&self.problems);
    }

    /// In a browser, the problems of a demo as it comes (not after the
    /// user's edits) also go to the console as warnings: the status line
    /// is drawn, so a test of the page cannot read it. Natively the tests
    /// read [`Showcase::problems`].
    fn report(&self, problems: &[String]) {
        #[cfg(target_arch = "wasm32")]
        if !self.edited {
            for p in problems {
                rf_platform::web::log(1, &format!("showcase: {}: {p}", self.demo().id));
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        let _ = problems;
    }

    /// Put the CSS and the markup on the stage (`markup`: build the
    /// copies again; else only the sheet changes).
    fn apply(&mut self, ui: &mut Ui, markup: bool) {
        self.problems.clear();
        let mut css_diags = Vec::new();
        match ui.set_stylesheet(DEMO_SHEET, &self.css) {
            Ok(()) => {}
            Err(diags) => {
                css_diags = diags.iter().map(|d| diagnostic(d.pos.line, d.pos.col, &d.message)).collect();
                self.problems.extend(diags.iter().map(|d| format!("CSS {}: {}", d.pos, d.message)));
            }
        }
        code::set_diagnostics(ui, self.nodes.css, css_diags);
        // the editors' completion follows: the variables and classes of
        // the new sheet, the classes and ids of the demo's markup
        self.assist.provider().set_markup(&self.markup);
        self.assist.refresh(ui);
        // a demo that waits for work this build does not have shows its
        // card, until an edit makes it work
        let gate = self.checks.get(&self.current).cloned();
        let gate = match gate {
            Some(c) if !c.ok() => {
                let now = check_demo(&self.css, &self.markup);
                if now.ok() { None } else { Some(now) }
            }
            _ => None,
        };
        self.gated = gate.is_some();
        let gate_node = self.nodes.gate;
        if let Some(check) = &gate {
            let needs = self.demo().needs.unwrap_or("newer work");
            let _ = ui.set(gate_node, "heading", format!("{}: needs {needs}", self.demo().title));
            let _ = ui.set(gate_node, "reason", format!("This build of renderfi does not have all the CSS this demo uses yet. It lights up when {needs} lands."));
            let _ = ui.set(gate_node, "details", check.problems.iter().take(6).cloned().collect::<Vec<_>>().join("\n"));
            let _ = ui.set_style(gate_node, "display: flex");
            self.clear_copies(ui);
            self.problems.extend(check.problems.iter().cloned());
        } else {
            let _ = ui.set_style(gate_node, "display: none");
            if markup || self.copies.is_none() {
                self.build(ui);
            }
        }
        self.show_status(ui);
    }

    fn clear_copies(&mut self, ui: &mut Ui) {
        self.extras.clear(ui, &mut self.widgets);
        if let Some(old) = self.copies.take() {
            let _ = ui.destroy(old);
        }
    }

    /// Build the copies of the demo on the stage, again: animations start
    /// over. The markup errors go to the markup editor.
    fn build(&mut self, ui: &mut Ui) {
        self.clear_copies(ui);
        let class = if self.count > 1 { "copies stress" } else { "copies" };
        // (line 3 of the text is the first line of the demo's markup)
        let mut src = format!("<box class=\"{class}\">\n");
        for i in 0..self.count {
            src.push_str(&format!("<box class=\"copy\" id=\"copy-{i}\"><box class=\"copy-in\">\n{}\n</box></box>\n", self.markup.trim()));
        }
        src.push_str("</box>");
        let mut diags = Vec::new();
        match ui.load_markup(&src) {
            Ok(root) => {
                let _ = ui.insert_child(self.nodes.stage, 0, root);
                self.copies = Some(root);
                self.trees.fill(ui, &mut self.widgets, root);
                self.extras.fill(ui, &mut self.widgets, root);
                motion_demo::fill(ui, root);
                virtual_demo::fill(ui, root);
                self.parity.fill(ui, root);
                self.nodes_per_copy = first_child(ui, root).map_or(0, |c| count_nodes(ui, c));
            }
            Err(errors) => {
                let lines = self.markup.trim().lines().count() as u32;
                for e in &errors {
                    // only the first copy's lines are the demo's own
                    let line = e.pos.line.saturating_sub(2);
                    if (1..=lines).contains(&line) {
                        diags.push(diagnostic(line, e.pos.col, &e.message));
                        self.problems.push(format!("markup {line}:{}: {}", e.pos.col, e.message));
                    } else if diags.is_empty() {
                        self.problems.push(format!("markup: {}", e.message));
                    }
                }
            }
        }
        code::set_diagnostics(ui, self.nodes.markup, diags);
    }

    /// The list at the left: the groups and their demos, with the filter.
    fn show_list(&self, ui: &mut Ui) {
        let filter = self.filter.to_lowercase();
        let mut rows = Vec::new();
        let mut shown = 0;
        for (folder, title) in GROUPS {
            let demos: Vec<(usize, &Demo)> = DEMOS
                .iter()
                .enumerate()
                .filter(|(_, d)| d.group() == *folder)
                .filter(|(_, d)| filter.is_empty() || d.title.to_lowercase().contains(&filter) || d.about.to_lowercase().contains(&filter) || title.to_lowercase().contains(&filter))
                .collect();
            if demos.is_empty() {
                continue;
            }
            rows.push(Row::new(format!("group-{folder}")).with("label", *title).with("class", "group").with("open", "").with("tag", ""));
            for (i, d) in demos {
                let waits = self.checks.get(&i).is_some_and(|c| !c.ok());
                let class = match (i == self.current, waits) {
                    (true, true) => "on waits",
                    (true, false) => "on",
                    (false, true) => "waits",
                    (false, false) => "",
                };
                rows.push(Row::new(d.id.replace('/', "-")).with("label", d.title).with("class", class).with("open", format!("open:{}", d.id)).with("tag", "soon"));
                shown += 1;
            }
        }
        ui.set_list("demos", rows);
        let waiting = self.checks.values().filter(|c| !c.ok()).count();
        ui.set_data("side.count", format!("{shown} of {} demos; {waiting} wait for work being merged", DEMOS.len()));
    }

    fn show_status(&self, ui: &mut Ui) {
        let status = ui.find("status");
        let text = match self.problems.as_slice() {
            [] if self.gated => String::new(),
            [] => format!("{}: applied. {} on the stage.", self.demo().id, plural(self.count, "copy", "copies")),
            [one] => one.clone(),
            [first, rest @ ..] => format!("{first}  (and {} more)", rest.len()),
        };
        ui.set_data("status.text", text);
        if let Some(s) = status {
            let _ = ui.set_class(s, "bad", !self.problems.is_empty() && !self.gated);
        }
    }

    /// The reduced motion switch: scrolls jump, and the rules in the demos'
    /// `@media (prefers-reduced-motion: reduce)` blocks hold (large motion
    /// fades or stops, spinners keep turning).
    fn set_reduced(&mut self, ui: &mut Ui, on: bool) {
        self.reduced = on;
        ui.set_reduced_motion(on);
    }

    fn set_speed(&mut self, ui: &mut Ui, speed: f64) {
        if self.clock.is_none() && (speed - 1.0).abs() > 1e-6 {
            self.clock = Some(Clock { ui: ui.now(), real: Instant::now() });
        }
        self.speed = speed;
        ui.set_data("speed.text", format!("{speed:.1}x"));
    }

    /// The zoom of the window (1: 100 %): the toolbar shows it, the window
    /// takes it (`Effect::Zoom`).
    pub fn set_zoom(&mut self, ui: &mut Ui, zoom: f32) {
        let zoom = zoom.clamp(rf_app::zoom::STEPS[0], rf_app::zoom::STEPS[rf_app::zoom::STEPS.len() - 1]);
        if zoom == self.zoom {
            return;
        }
        self.zoom = zoom;
        ui.set_data("zoom.text", format!("{:.0}%", zoom * 100.0));
        self.effects.push(Effect::Zoom(zoom));
    }

    /// The zoom of the window (1: 100 %).
    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    /// The window loop calls this before each turn: the UI clock runs at
    /// the speed of the slider. At 1x (and before the slider moved) it is
    /// the real clock, with the frame clock's present times.
    pub fn tick_clock(&mut self, ui: &mut Ui, now: Instant) {
        if let Some(c) = &mut self.clock {
            c.ui += now.saturating_duration_since(c.real).as_secs_f64() * self.speed;
            c.real = now;
            ui.set_time(c.ui);
        }
    }

    /// The window showed a frame at `now`: the frame rate line at the
    /// top, brought up to date four times a second. The rate is of the
    /// frames the display got (`AppWindow::presented`), measured over the
    /// frames that come one after the other, never over a time without
    /// frames, and only once they span a quarter second
    /// (`rf_app::frame_rate`).
    pub fn frame_drawn(&mut self, ui: &mut Ui, now: Instant) {
        let p = &mut self.perf;
        if std::mem::take(&mut p.refresh) {
            return; // (the frame that shows the idle line)
        }
        // after a pause, the rate starts again
        if p.frames.back().is_some_and(|t| now.duration_since(*t) >= IDLE) {
            p.frames.clear();
            p.shown_at = None;
        }
        p.frames.push_back(now);
        while p.frames.front().is_some_and(|t| now.duration_since(*t) > Duration::from_secs(1)) {
            p.frames.pop_front();
        }
        if p.shown_at.is_some_and(|t| now.duration_since(t) < Duration::from_millis(250)) {
            return;
        }
        // no rate before the frames span a quarter second: two frames
        // close together (a hover after a pause) are no rate (the idle
        // line stays)
        let Some(fps) = rf_app::frame_rate(&p.frames) else { return };
        let n = p.frames.len();
        p.shown_at = Some(now);
        p.idle = false;
        let last = (p.frames[n - 1] - p.frames[n - 2]).as_secs_f64() * 1e3;
        // (fixed widths: the numbers change, the line keeps its length)
        let line = format!("{fps:>3.0} fps {last:>5.1} ms  {}  {:>5} nodes", plural(self.count, "copy", "copies"), self.count * self.nodes_per_copy);
        ui.set_data("perf.line", line);
    }

    /// When the frame rate line is due to say [`IDLE_LINE`]: [`IDLE`]
    /// after the last frame (add it to the loop's timeout). `None`: it
    /// says so already.
    pub fn idle_in(&self, now: Instant) -> Option<Duration> {
        let last = *self.perf.frames.back()?;
        (!self.perf.idle).then(|| (last + IDLE).saturating_duration_since(now))
    }

    /// No frame was drawn for [`IDLE`]: the line says [`IDLE_LINE`]. True
    /// when it changed (the window draws one frame for it, not counted).
    fn show_idle(&mut self, ui: &mut Ui) -> bool {
        if self.idle_in(Instant::now()).is_none_or(|d| !d.is_zero()) {
            return false;
        }
        let p = &mut self.perf;
        (p.idle, p.refresh) = (true, true);
        p.frames.clear();
        ui.set_data("perf.line", IDLE_LINE.to_string());
        true
    }

    /// Keep the dock layouts of the demos in `saved` between runs (the
    /// window app does; the tests do not).
    pub fn remember(&mut self, saved: rf_app::SavedState) {
        self.extras.remember(saved);
    }

    /// Keep the entries of the desktop autofill store (the AutoFill demo)
    /// in the system's secret store, not in memory. Only the window app
    /// calls it: the tests never touch the user's secrets.
    pub fn use_system_store(&mut self) {
        self.extras.use_system_store();
    }

    /// The saved state of [`Showcase::remember`].
    pub fn saved(&mut self) -> Option<&mut rf_app::SavedState> {
        self.extras.saved()
    }

    /// When the saved state writes its changes (add it to the loop's timeout).
    pub fn saved_timeout(&self) -> Option<Duration> {
        self.extras.saved_timeout()
    }

    /// When the loop must run without input: a waiting edit, a tooltip.
    pub fn wake_at(&self) -> Option<f64> {
        [self.pending.map(|(_, at)| at), self.widgets.wake_at(), self.trees.wake_at(), self.extras.wake_at()].into_iter().flatten().reduce(f64::min)
    }

    /// One input event; the showcase's own actions are handled here, the
    /// rest come back.
    pub fn input(&mut self, ui: &mut Ui, event: Input) -> Vec<Action> {
        // region: zoom-keys
        // Ctrl + (or Ctrl =), Ctrl - and Ctrl 0, also in a text field
        if let Some(key) = rf_app::zoom::shortcut(&event) {
            self.set_zoom(ui, key.apply(self.zoom));
            return Vec::new();
        }
        // endregion
        let actions = self.widgets.input(ui, event);
        self.take(ui, actions)
    }

    /// Actions that did not come from [`Showcase::input`] (made during a
    /// frame, or asked for by a screen reader): handled here, the rest
    /// come back.
    pub fn take(&mut self, ui: &mut Ui, actions: Vec<Action>) -> Vec<Action> {
        let rest = self.widgets.handle_all(ui, actions);
        rest.into_iter().filter(|a| !self.handle(ui, a)).collect()
    }

    /// After every `Ui::update`: the widgets, and a waiting edit whose
    /// time has come. True: something changed, update again.
    pub fn frame(&mut self, ui: &mut Ui) -> bool {
        let mut changed = self.trees.frame(ui, &mut self.widgets);
        changed |= self.extras.frame(ui);
        changed |= self.parity.frame(ui);
        changed |= self.widgets.frame(ui);
        changed |= self.show_idle(ui);
        if std::mem::take(&mut self.show_choice) {
            self.show_choice_in_list(ui);
            changed = true;
        }
        let narrow = ui.data(&format!("media.{NARROW_SIGNAL}")) == Some(&renderfi::Value::Bool(true));
        if narrow != self.narrow {
            self.set_narrow(ui, narrow);
            changed = true;
        }
        let made = self.widgets.take_actions();
        let made: Vec<Action> = made.into_iter().chain(ui.take_actions()).collect();
        if !made.is_empty() {
            self.take(ui, made);
            changed = true;
        }
        if let Some((source, at)) = self.pending
            && ui.now() >= at
        {
            self.pending = None;
            self.apply(ui, source == Source::Markup);
            changed = true;
        }
        // warnings of styling the demo: the status line shows them
        let warnings = ui.take_warnings();
        if !warnings.is_empty() {
            self.report(&warnings);
            self.problems.extend(warnings);
            self.show_status(ui);
            changed = true;
        }
        changed
    }

    /// The action of the app or of a demo. True when it was one.
    fn handle(&mut self, ui: &mut Ui, a: &Action) -> bool {
        let name = &*a.name;
        if let Some(id) = name.strip_prefix("open:") {
            if let Some(i) = demos::find(id) {
                self.open(ui, i);
                // a narrow screen: the drawer and the code sheet close, the demo shows
                self.close_overlays(ui);
            }
            return true;
        }
        if self.trees.handle(ui, &mut self.widgets, a) || self.extras.handle(ui, &mut self.widgets, a) || gesture_demo::handle(ui, a) || rich_demo::handle(ui, a) || math_demo::handle(ui, a) || motion_demo::handle(ui, a) || virtual_demo::handle(ui, a) || self.parity.handle(ui, a) {
            return true;
        }
        if let Some(selector) = name.strip_prefix("scroll:") {
            self.scroll(ui, a.node, selector);
            return true;
        }
        if let Some(selector) = name.strip_prefix("off:") {
            if let Some(target) = in_copy(ui, a.node, selector) {
                // a press on the switch itself does not dismiss: its own
                // click toggles it (as a popover's button does on the web)
                let on_switch = a.event == "dismiss" && (a.target == target || ancestors(ui, a.target).contains(&target));
                if !on_switch {
                    let _ = ui.set_class(target, "on", false);
                }
            }
            return true;
        }
        match (name, a.event) {
            ("toggle", "click") => {
                let _ = ui.toggle_class(a.node, "on");
            }
            ("replay", "click") => {
                if let Some(copy) = ancestors(ui, a.node).into_iter().find(|&n| ui.has_class(n, "copy")) {
                    let mut stack = vec![copy];
                    while let Some(n) = stack.pop() {
                        ui.replay_animations(Some(n));
                        stack.extend(ui.context().node(n).map(|n| n.children.clone()).unwrap_or_default());
                    }
                }
            }
            ("pick", "click") => {
                for n in siblings(ui, a.node) {
                    let _ = ui.set_class(n, "on", n == a.node);
                }
            }
            ("app.replay", "click") => {
                if !self.gated {
                    self.build(ui);
                }
            }
            ("app.reset", "click") => self.open(ui, self.current),
            ("app.speed", "change") => {
                let v = slider::value(ui, a.node);
                self.set_speed(ui, v);
            }
            ("app.zoom-out", "click") => self.set_zoom(ui, rf_app::zoom::step_out(self.zoom)),
            ("app.zoom-in", "click") => self.set_zoom(ui, rf_app::zoom::step_in(self.zoom)),
            ("app.zoom-reset", "click") => self.set_zoom(ui, 1.0),
            ("app.stress", "change") => {
                self.effects.push(Effect::Haptic);
                self.count = radio::value(ui, a.node).parse().unwrap_or(1).max(1);
                if !self.gated {
                    self.build(ui);
                }
                self.show_status(ui);
            }
            ("app.reduced", "change") => {
                let on = check::checked(ui, a.node);
                self.set_reduced(ui, on);
            }
            ("app.skin", "change") => {
                // the switch of the header, or the select of the drawer
                let name = if ui.find("skin-pick") == Some(a.node) { select::value(ui, a.node) } else { radio::value(ui, a.node) };
                self.set_skin(ui, &name, self.scheme);
            }
            // the Glass control of Liquid Glass: Clear or Tinted, or the slider
            ("app.glass-mode", "change") => {
                let clarity = if radio::value(ui, a.node) == "tinted" { GLASS_TINTED } else { GLASS_CLEAR };
                self.set_glass(ui, clarity);
            }
            ("app.glass-clarity", "change") => {
                let v = slider::value(ui, a.node) as f32;
                self.set_glass(ui, v);
            }
            ("app.copycss", "click") => {
                // the skin on show (Platform: the skin it chose), as the window's clipboard text
                let css = self.skin.css();
                let text = format!("Copied {}.css ({})", self.skin.name(), plural(css.lines().count(), "line", "lines"));
                ui.push_clipboard_request(renderfi::ClipboardRequest::Set { primary: false, clip: renderfi::Clip { text: css.to_string(), html: None } });
                let _ = self.widgets.toast(ui, &text, ToastKind::Success, 2.0);
            }
            ("app.scheme", "change") => {
                let scheme = if check::checked(ui, a.node) { Scheme::Dark } else { Scheme::Light };
                let name = self.skin_choice.clone();
                self.set_skin(ui, &name, scheme);
            }
            ("app.filter", "change") => {
                // (a search-field keeps its typed text in `text`, like input)
                self.filter = ui.get(a.node, "text").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
                self.show_list(ui);
                // a shorter list starts at its top
                if let Some(list) = ui.find("list") {
                    ui.scroll_to(list, renderfi::ScrollOptions { y: Some(0.0), behavior: ScrollBehavior::Instant, ..Default::default() });
                }
            }
            ("app.profiler", "click") => self.effects.push(Effect::Profiler),
            // the CSS and markup pane: hidden gives the stage the whole height
            ("app.code", "click") => {
                self.effects.push(Effect::Haptic);
                let shown = ui.toggle_class(a.node, "on").unwrap_or(true);
                if let Some(main) = ui.find("main") {
                    let _ = ui.set_class(main, "no-code", !shown);
                }
            }
            ("app.inspector", "click") => self.effects.push(Effect::Inspector),
            // a narrow screen: the menu button and the drawer's close button
            ("app.menu", "click") => {
                if let Some(nav) = ui.find("nav") {
                    let open = !rf_widgets::drawer::is_open(ui, nav);
                    let _ = self.widgets.set_drawer_open(ui, nav, open);
                    // (the rows have a place after the next layout)
                    self.show_choice = open;
                }
            }
            // a narrow screen: the code as a sheet over the window
            ("app.code-sheet", "click") => {
                if let Some(main) = ui.find("main") {
                    let _ = ui.toggle_class(main, "sheet");
                }
            }
            ("edit.css", _) => self.edited(ui, Source::Css),
            ("edit.markup", _) => self.edited(ui, Source::Markup),
            _ => return false,
        }
        true
    }

    /// The window is narrow ([`NARROW`]) or no longer: the list of demos
    /// and the skin switch, Glass, Copy CSS and Dark go into the drawer `#nav`,
    /// or back to their places. The rest of the narrow layout is CSS (the
    /// `@media` rules of showcase.rfml).
    fn set_narrow(&mut self, ui: &mut Ui, narrow: bool) {
        self.narrow = narrow;
        if narrow {
            // (the places first: the moves change them)
            self.homes = NARROW_MOVES
                .iter()
                .filter_map(|(id, _)| {
                    let node = ui.find(id)?;
                    let home = ui.context().node(node)?.parent?;
                    Some((node, home, siblings(ui, node).iter().position(|&c| c == node)?))
                })
                .collect();
            for (id, into) in NARROW_MOVES {
                let (Some(node), Some(into)) = (ui.find(id), ui.find(into)) else { continue };
                // the list after the drawer's head, the rest at the end
                let r = if id == "side" { ui.insert_child(into, 1, node) } else { ui.append_child(into, node) };
                debug_assert!(r.is_ok(), "move #{id}: {r:?}");
            }
        } else {
            self.close_overlays(ui);
            let mut homes = std::mem::take(&mut self.homes);
            homes.sort_by_key(|&(_, _, at)| at);
            for (node, home, at) in homes {
                let r = ui.insert_child(home, at, node);
                debug_assert!(r.is_ok(), "move back: {r:?}");
            }
        }
    }

    /// The list in the drawer shows the open demo: its row in the middle
    /// of the list, at once (no glide while the drawer slides in), with the
    /// focus, so a screen reader starts there.
    fn show_choice_in_list(&mut self, ui: &mut Ui) {
        let Some(row) = ui.select("#list demo-link.on").ok().and_then(|v| v.first().copied()) else { return };
        ui.scroll_into_view(row, ScrollIntoView { block: ScrollAlign::Center, inline: ScrollAlign::Nearest, behavior: ScrollBehavior::Instant });
        ui.focus(Some(row));
    }

    /// The window is narrow (see [`NARROW`]).
    pub fn is_narrow(&self) -> bool {
        self.narrow
    }

    /// Close the drawer of the list and the code sheet (a narrow screen).
    fn close_overlays(&mut self, ui: &mut Ui) {
        if let Some(nav) = ui.find("nav")
            && rf_widgets::drawer::is_open(ui, nav)
        {
            let _ = self.widgets.set_drawer_open(ui, nav, false);
        }
        if let Some(main) = ui.find("main") {
            let _ = ui.set_class(main, "sheet", false);
        }
    }

    /// An editor's events: a change waits for [`DEBOUNCE`] seconds of
    /// quiet (on the clock at the current speed), then applies. (Copy and
    /// paste go through the window's clipboard by themselves.)
    fn edited(&mut self, ui: &mut Ui, source: Source) {
        let node = match source {
            Source::Css => self.nodes.css,
            Source::Markup => self.nodes.markup,
        };
        let mut changed = false;
        for event in code::take_events(ui, node) {
            match event {
                CodeEvent::Change(_) | CodeEvent::Resync => changed = true,
                // a completion list, a hover doc, an image preview
                other => {
                    self.assist.handle_with(ui, &mut self.widgets, node, &other);
                }
            }
        }
        if !changed {
            return;
        }
        let text = code::text(ui, node).unwrap_or_default();
        let old = match source {
            Source::Css => &mut self.css,
            Source::Markup => &mut self.markup,
        };
        if *old == text {
            return;
        }
        *old = text;
        // a markup edit also rebuilds when a CSS edit waits
        let source = match self.pending {
            Some((Source::Markup, _)) => Source::Markup,
            _ => source,
        };
        self.pending = Some((source, ui.now() + DEBOUNCE * self.speed));
        self.edited = true;
    }

    /// Glide the node `selector` finds in the copy of the demo that `from`
    /// is in into view.
    fn scroll(&mut self, ui: &mut Ui, from: NodeId, selector: &str) {
        if let Some(target) = in_copy(ui, from, selector) {
            let behavior = if self.reduced { ScrollBehavior::Instant } else { ScrollBehavior::Smooth };
            ui.scroll_into_view(target, ScrollIntoView { block: ScrollAlign::Nearest, inline: ScrollAlign::Center, behavior });
        }
    }
}

/// The first node that `selector` finds in the copy of the demo that
/// `from` is in.
pub(crate) fn in_copy(ui: &Ui, from: NodeId, selector: &str) -> Option<NodeId> {
    let copy = ancestors(ui, from).into_iter().find(|&n| ui.has_class(n, "copy"))?;
    let Ok(renderfi::Value::String(id)) = ui.get(copy, "id") else { return None };
    ui.select(&format!("#{id} {selector}")).ok()?.first().copied()
}

/// The nodes of the type `name` at `root` and below it, in tree order.
pub(crate) fn of_type(ui: &Ui, root: NodeId, name: &str) -> Vec<NodeId> {
    let ctx = ui.context();
    let Some(ty) = ctx.registry().find(ctx.intern(name)) else { return Vec::new() };
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        let Some(node) = ctx.node(n) else { continue };
        stack.extend(node.children.iter().rev().copied());
        if node.ty == ty {
            out.push(n);
        }
    }
    out
}

/// A diagnostic for a code editor at a source position (`line` and
/// `col` from 1), one character long.
fn diagnostic(line: u32, col: u32, message: &str) -> Diagnostic {
    let start = Pos::new(line.saturating_sub(1) as usize, col.saturating_sub(1) as usize);
    let end = Pos::new(start.line, start.col + 1);
    Diagnostic { start, end, severity: Severity::Error, message: message.to_string(), source: "renderfi".into() }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn first_child(ui: &Ui, node: NodeId) -> Option<NodeId> {
    ui.context().node(node).and_then(|n| n.children.first().copied())
}

/// The node and every node below it.
fn count_nodes(ui: &Ui, node: NodeId) -> usize {
    let kids = ui.context().node(node).map(|n| n.children.clone()).unwrap_or_default();
    1 + kids.into_iter().map(|k| count_nodes(ui, k)).sum::<usize>()
}

/// The children of the node's parent (the node too).
fn siblings(ui: &Ui, node: NodeId) -> Vec<NodeId> {
    let ctx = ui.context();
    ctx.node(node).and_then(|n| n.parent).and_then(|p| ctx.node(p)).map(|p| p.children.clone()).unwrap_or_default()
}

/// The node's parent, its parent, and so on up to the root.
pub(crate) fn ancestors(ui: &Ui, node: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut at = ui.context().node(node).and_then(|n| n.parent);
    while let Some(n) = at {
        out.push(n);
        at = ui.context().node(n).and_then(|n| n.parent);
    }
    out
}
