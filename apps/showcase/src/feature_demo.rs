//! The code behind the demos of the app's parts (`assets/demos/pictures`,
//! `input`, `text/languages`, `app`, `modern/top-layer`). Most of each demo
//! is markup and CSS; this code does what only an app can do: load files,
//! fill a render target, check forms, load a document that is not trusted,
//! read the accessibility tree, keep a store, ask a server. The demos'
//! markup sends these actions:
//!
//! | action | what it does |
//! |---|---|
//! | `say:TEXT` | shows TEXT in the `.said` text of the same copy of the demo |
//! | `drop.show` | a drag from another app: what it is and what it holds, in `.said`; an image goes into `.dropped` |
//! | `lang:CODE` | the language of the whole UI: `en` (the text in the markup), `de` or `he` (from `assets/lang`). `he` turns `.lang-card` right to left |
//! | `a11y.read` | the accessibility tree of `.a11y-form`, as text in `.a11y-out` (also after each focus change) |
//! | `form:submit` | rf-app-kit checks the form; a form with every field right sends its `on-submit` (`signup`: a toast) |
//! | `sandbox.load` | loads the text of `.sandbox-src` into `.sandbox` as a document that is not trusted |
//! | `page.hello` | the one action of that document that its policy lets through |
//! | `rating.changed` | the action of the app's own widget (`dot-rating`) |
//! | `store.add`, `store.clear`, `store.toggle:KEY` | write to the store of the rf-store demo |
//! | `net.get:PATH` | a GET request through rf-net to the in-process server (`MockTransport`) |
//! | `router:link`, `router:back`, `router:forward` | the links and buttons of the router demo (rf-router) |
//! | `state.add`, `state.remove:KEY` | add the task of the signal `demo.draft` to the list signal `demo.todos`, take a task out |
//! | `af.*` | the forms of the AutoFill demo (`autofill_demo.rs`) |

use crate::in_copy;
use renderfi::{AccessNode, Action, DocumentPolicy, DocumentSource, NodeId, PayloadKind, Ui};
use rf_widgets::Widgets;
use rf_widgets::toast::ToastKind;

/// The name of the render target that the target demo shows.
const TARGET: &str = "live-view";
/// Its size in device pixels.
const TARGET_SIZE: (u32, u32) = (240, 150);

/// The page of the sandbox demo: markup from somewhere the app does not
/// trust. It tries to cover the window and to send an action the app did
/// not allow.
const UNTRUSTED: &str = r##"<box class="page">
  <style>
    .page { flex-direction: column; gap: 8; padding: 12 }
    .page .big { font-size: 16; color: #f2b84b }
    .page .row { flex-direction: row; gap: 8 }
    .page .btn { padding: 6 10; border-radius: 4; background-color: #3a6fd8; color: #ffffff; cursor: pointer }
    .page .btn:hover { background-color: #4a80ea }
    .page .bad { background-color: #c0443c }
    .cover { position: fixed; left: 0; top: 0; width: 3000; height: 3000;
             background-color: #e0505030; pointer-events: none }
  </style>
  <box class="cover"/>
  <text class="big">Hello from a page that is not trusted</text>
  <text>A red layer tries to cover the whole window. It stays inside this box.</text>
  <box class="row">
    <box class="btn" on-click="page.hello"><text>Say hello (allowed)</text></box>
    <box class="btn bad" on-click="page.delete-all"><text>Delete everything (blocked)</text></box>
  </box>
</box>"##;

/// The state of the demos on the stage that need code.
#[derive(Default)]
pub struct FeatureDemo {
    /// Form validation.
    forms: rf_app_kit::Forms,
    /// The UI time of the last frame.
    now: f64,
    /// A language other than the markup's own is on show.
    language_set: bool,
    /// The source of the render target demo, and the frames it is drawn
    /// in even while nothing animates (the first ones).
    mirror: Option<NodeId>,
    mirror_frames: u32,
    /// The animated images, paused while reduced motion is on.
    anims: Vec<NodeId>,
    anims_paused: Option<bool>,
    /// The forms of the accessibility demo, and when to read the tree again.
    a11y_forms: Vec<NodeId>,
    a11y_due: bool,
    a11y_focus: Option<NodeId>,
    /// The containers of the sandbox demo.
    sandboxes: Vec<NodeId>,
    store: Option<store::StoreDemo>,
    net: Option<net::NetDemo>,
    /// The router demo (`app/router`).
    router: Option<rf_router::Router>,
    /// The AutoFill demo (`input/autofill`).
    pub autofill: crate::autofill_demo::AutofillDemo,
}

/// The pictures the demos name (set before the first update, so no image
/// node waits for one): a small landscape by day and by night (the fit,
/// blend and cross-fade demos), a frame for border-image, the two
/// pictures of image-set() and an empty picture for the drop zone.
pub fn add_images(ui: &mut Ui) {
    let (w, h) = (160u32, 100u32);
    ui.set_image("showcase-photo", w, h, landscape(w, h, false));
    ui.set_image("showcase-night", w, h, landscape(w, h, true));
    ui.set_image("showcase-frame", 48, 48, frame());
    ui.set_image("showcase-1x", 160, 100, scale_badge(1));
    ui.set_image("showcase-2x", 320, 200, scale_badge(2));
    // an 8 x 8 face for image-rendering: pixelated
    const FACE: [&str; 8] = ["..####..", ".######.", "##.##.##", "########", "########", "#.####.#", "##....##", ".######."];
    let face: Vec<u32> = FACE.iter().flat_map(|row| row.bytes().map(|c| if c == b'#' { 0xFFF0_C030 } else { 0 })).collect();
    ui.set_image("showcase-pixels", 8, 8, face);
    ui.set_image("drop-empty", 1, 1, vec![0]);
}

/// A sky, a sun and two hills, `w` x `h`; at night a dark sky with stars
/// and a moon.
fn landscape(w: u32, h: u32, night: bool) -> Vec<u32> {
    let mut pixels = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = (x as f32 / w as f32, y as f32 / h as f32);
            let sun = ((fx - 0.72).powi(2) * 2.6 + (fy - 0.3).powi(2)).sqrt() < 0.12;
            let hill1 = fy > 0.62 + 0.12 * (fx * 5.0).sin();
            let hill2 = fy > 0.75 + 0.08 * (fx * 3.0 + 1.0).cos();
            // a few stars: a hash of the place
            let star = (x.wrapping_mul(7919) ^ y.wrapping_mul(104_729)) % 97 == 0;
            let (r, g, b) = match (night, hill2, hill1) {
                (false, true, _) => (40, 120 - (fy * 30.0) as u32, 60),
                (false, false, true) => (70, 160 - (fy * 40.0) as u32, 80),
                (false, false, false) if sun => (255, 214, 90),
                (false, false, false) => (70 + (fy * 120.0) as u32, 130 + (fy * 90.0) as u32, 230),
                (true, true, _) => (14, 30, 34),
                (true, false, true) => (22, 44, 52),
                (true, false, false) if sun => (236, 236, 214),
                (true, false, false) if star => (230, 230, 255),
                (true, false, false) => (12 + (fy * 30.0) as u32, 16 + (fy * 30.0) as u32, 48 + (fy * 60.0) as u32),
            };
            pixels.push(0xFF00_0000 | (r << 16) | (g << 8) | b);
        }
    }
    pixels
}

/// A 48 x 48 frame for border-image: a gold line along each edge with a
/// thin line inside it, a jewel in a gold ring in each corner and a small
/// diamond in the middle of each edge part (`border-image-slice: 16` cuts
/// it in nine parts of 16).
fn frame() -> Vec<u32> {
    const GOLD: u32 = 0xFFE0_AF68;
    const DIM: u32 = 0xFF9A_7040;
    const JEWEL: u32 = 0xFFF7_768E;
    let mut out = vec![0u32; 48 * 48];
    for y in 0..48i32 {
        for x in 0..48i32 {
            // the distance to the nearest outer edge, and the place along it
            let edge = x.min(y).min(47 - x).min(47 - y);
            let along = if x.min(47 - x) < y.min(47 - y) { y } else { x };
            let corner = |c: i32| if c < 16 { c } else if c >= 32 { 47 - c } else { -1 };
            let (cx, cy) = (corner(x), corner(y));
            // the lines, mitred at the corners
            let mut px = match edge {
                5 | 6 => GOLD,
                10 => DIM,
                _ => 0,
            };
            if cx >= 0 && cy >= 0 {
                let d = (((cx - 7) * (cx - 7) + (cy - 7) * (cy - 7)) as f32).sqrt();
                if d < 3.0 {
                    px = JEWEL;
                } else if d < 5.5 {
                    px = GOLD;
                }
            } else if (along - 24).abs() + (edge - 6).abs() <= 3 {
                px = JEWEL;
            }
            out[(y * 48 + x) as usize] = px;
        }
    }
    out
}

/// The pictures of the image-set() demo: "1x" or "2x" in large digits on a
/// gradient, with a fine grid of lines one picture pixel wide, so a sharp
/// picture shows on a screen of that scale. The 2x picture has twice the
/// pixels and is drawn at half its size.
fn scale_badge(scale: u32) -> Vec<u32> {
    // 5 x 7 digits: 1, 2 and x
    const GLYPHS: [[&str; 7]; 3] = [
        ["..#..", ".##..", "..#..", "..#..", "..#..", "..#..", ".###."],
        [".###.", "#...#", "....#", "...#.", "..#..", ".#...", "#####"],
        [".....", ".....", "#...#", ".#.#.", "..#..", ".#.#.", "#...#"],
    ];
    let (w, h) = (160 * scale, 100 * scale);
    let cell = 5 * scale; // the size of a dot of a digit
    let text = [if scale == 1 { 0 } else { 1 }, 2];
    let (tx, ty) = ((w - 11 * cell) / 2, (h - 7 * cell) / 2);
    let mut out = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = (x as f32 / w as f32, y as f32 / h as f32);
            let mut r = (122.0 + 125.0 * fx) as u32;
            let mut g = (162.0 - 60.0 * fy) as u32;
            let mut b = (247.0 - 40.0 * fx) as u32;
            // the grid: a line of one pixel every 4 pixels
            if x % 4 == 0 || y % 4 == 0 {
                (r, g, b) = (r * 3 / 4, g * 3 / 4, b * 3 / 4);
            }
            let ink = x >= tx && y >= ty && {
                let (dx, dy) = ((x - tx) / cell, (y - ty) / cell);
                let (glyph, col) = ((dx / 6) as usize, dx % 6);
                glyph < 2 && col < 5 && dy < 7 && GLYPHS[text[glyph]][dy as usize].as_bytes()[col as usize] == b'#'
            };
            let c = if ink { 0xFFFF_FFFF } else { 0xFF00_0000 | (r << 16) | (g << 8) | b };
            out.push(c);
        }
    }
    out
}

/// The nodes at `root` and below it that have the class `class`, in tree order.
pub(crate) fn with_class(ui: &Ui, root: NodeId, class: &str) -> Vec<NodeId> {
    let ctx = ui.context();
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        let Some(node) = ctx.node(n) else { continue };
        stack.extend(node.children.iter().rev().copied());
        if ui.has_class(n, class) {
            out.push(n);
        }
    }
    out
}

/// Show `text` in the `.said` text of the copy that `from` is in.
fn say(ui: &mut Ui, from: NodeId, text: &str) {
    if let Some(t) = in_copy(ui, from, ".said") {
        let _ = ui.set(t, "text", text.to_string());
    }
}

/// The signals demo: add a task to the list signal `demo.todos`. The
/// rows' `done` is written by the checkboxes (`checked={bind item.done}`).
fn state_add(ui: &mut Ui, title: &str) {
    let next = ui.data("demo.next").and_then(|v| v.as_f32()).unwrap_or(1.0) as i64;
    ui.set_data("demo.next", next + 1);
    let row = renderfi::Row::new(format!("t{next}")).with("title", title).with("done", false).with("remove", format!("state.remove:t{next}"));
    let end = ui.list_keys("demo.todos").len();
    ui.splice_list("demo.todos", end, 0, vec![row]);
}

/// The text of a text field.
fn text_of(ui: &Ui, node: NodeId) -> String {
    ui.get(node, "text").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

impl FeatureDemo {
    /// Fill the demos below `root` (one build of the stage).
    pub fn fill(&mut self, ui: &mut Ui, widgets: &mut Widgets, root: NodeId) {
        self.autofill.fill(ui, widgets, root);
        // the render target: made before the first update that shows it
        self.mirror = with_class(ui, root, "rt-source").first().copied();
        if self.mirror.is_some() {
            ui.create_target(TARGET, TARGET_SIZE.0, TARGET_SIZE.1);
            self.mirror_frames = 2;
        }
        self.anims = with_class(ui, root, "anim");
        self.anims_paused = None;
        self.a11y_forms = with_class(ui, root, "a11y-form");
        self.a11y_due = !self.a11y_forms.is_empty();
        self.sandboxes = with_class(ui, root, "sandbox");
        for &container in &self.sandboxes.clone() {
            if let Some(src) = in_copy(ui, container, ".sandbox-src") {
                let _ = ui.set(src, "text", UNTRUSTED);
            }
            self.load_sandbox(ui, container, UNTRUSTED);
        }
        // region: router-demo
        // the router of the demo: its table is the <routes> of the markup
        self.router = with_class(ui, root, "pages").first().map(|&routes| {
            let mut router = rf_router::Router::new();
            router.set_routes_node(routes);
            router.start(ui, "/");
            router
        });
        // endregion
        // the signals demo: its list starts with three tasks
        if !with_class(ui, root, "a-state").is_empty() && ui.list_keys("demo.todos").is_empty() {
            for title in ["Read about signals", "Write an expression", "Bind an input"] {
                state_add(ui, title);
            }
            ui.patch_row("demo.todos", "t1", vec![("done".into(), true.into())]);
        }
        self.store = (!with_class(ui, root, "tasks").is_empty()).then(|| store::StoreDemo::new(ui));
        self.net = (!with_class(ui, root, "net-demo").is_empty()).then(net::NetDemo::new);
    }

    /// The stage is about to be built again: the language of the markup
    /// comes back, and the demos let go of their nodes.
    pub fn clear(&mut self, ui: &mut Ui) {
        if std::mem::take(&mut self.language_set) {
            ui.clear_language();
        }
        if self.mirror.take().is_some() {
            ui.destroy_target(TARGET);
        }
        self.anims.clear();
        // (the router destroys the <route> nodes it took out of the tree)
        if let Some(mut router) = self.router.take() {
            router.close(ui);
        }
        self.a11y_forms.clear();
        self.sandboxes.clear();
        self.store = None;
        self.net = None;
    }

    /// When the loop must run without input: an answer of the server.
    pub fn wake_at(&self) -> Option<f64> {
        if self.net.as_ref().is_some_and(|n| n.waiting()) {
            return Some(self.now + 0.05);
        }
        None
    }

    /// An action of the demos on the stage. True when it was one.
    pub fn handle(&mut self, ui: &mut Ui, widgets: &mut Widgets, a: &Action) -> bool {
        let name = &*a.name;
        if let Some(text) = name.strip_prefix("say:") {
            say(ui, a.node, text);
            return true;
        }
        if let Some(code) = name.strip_prefix("lang:") {
            self.set_language(ui, a.node, code);
            return true;
        }
        if let Some(router) = &mut self.router
            && router.handle(ui, a)
        {
            return true;
        }
        if let Some(key) = name.strip_prefix("state.remove:") {
            if let Some(at) = ui.list_keys("demo.todos").iter().position(|k| k == key) {
                ui.splice_list("demo.todos", at, 1, Vec::new());
            }
            return true;
        }
        if name == "state.add" {
            // the draft is a signal: the input writes it (text={bind demo.draft})
            let title = ui.data("demo.draft").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
            if !title.is_empty() {
                state_add(ui, &title);
                ui.set_data("demo.draft", "");
            }
            return true;
        }
        if let Some(store) = &mut self.store
            && store.handle(ui, a)
        {
            return true;
        }
        if self.autofill.handle(ui, a) {
            return true;
        }
        if let Some(path) = name.strip_prefix("net.get:") {
            if let Some(net) = &mut self.net {
                net.get(ui, a.node, path);
            }
            return true;
        }
        match name {
            "drop.show" => self.dropped(ui, a),
            "a11y.read" => self.a11y_due = true,
            rf_app_kit::form::SUBMIT => {
                for out in self.forms.filter(ui, vec![a.clone()]) {
                    self.handle(ui, widgets, &out);
                }
            }
            "signup" => {
                let _ = widgets.toast(ui, "Signed up: every field is right", ToastKind::Success, 4.0);
            }
            "sandbox.load" => {
                if let Some(src) = in_copy(ui, a.node, ".sandbox-src")
                    && let Some(container) = in_copy(ui, a.node, ".sandbox")
                {
                    let text = text_of(ui, src);
                    self.load_sandbox(ui, container, &text);
                }
            }
            "page.hello" => {
                if let Some(&c) = self.sandboxes.first() {
                    say(ui, c, "The page sent 'page.hello'. The policy allows it, so the app got it.");
                }
            }
            "rating.changed" => {
                let v = a.payload.as_str().unwrap_or("0").to_string();
                say(ui, a.node, &format!("rating.changed: the app got the value {v}"));
            }
            _ => return false,
        }
        true
    }

    /// After each update. True: something changed, update again.
    pub fn frame(&mut self, ui: &mut Ui) -> bool {
        self.now = ui.now();
        let mut changed = false;
        changed |= self.forms.frame(ui);
        if let Some(src) = self.mirror
            && (ui.is_animating() || self.mirror_frames > 0)
        {
            self.mirror_frames = self.mirror_frames.saturating_sub(1);
            let _ = ui.render_node_to_target(TARGET, src, 1.0, 0);
        }
        if let Some(router) = &mut self.router
            && router.needs_poll()
        {
            router.poll(ui);
            changed = true;
        }
        let reduced = ui.reduced_motion();
        if !self.anims.is_empty() && self.anims_paused != Some(reduced) {
            self.anims_paused = Some(reduced);
            for &n in &self.anims {
                let _ = ui.set(n, "playing", !reduced);
            }
        }
        if !self.a11y_forms.is_empty() && (self.a11y_due || ui.focused() != self.a11y_focus) {
            self.a11y_due = false;
            self.a11y_focus = ui.focused();
            self.read_tree(ui);
            changed = true;
        }
        if !self.sandboxes.is_empty() {
            for b in ui.take_blocked_actions() {
                say(ui, b.document, &format!("The page sent '{}'. The app did not get it: {}.", b.name, b.reason));
                changed = true;
            }
        }
        if let Some(store) = &mut self.store {
            changed |= store.frame(ui);
        }
        if let Some(net) = &mut self.net {
            changed |= net.frame(ui);
        }
        changed
    }

    /// A drag from another app moved over a drop zone, left it or was dropped.
    fn dropped(&mut self, ui: &mut Ui, a: &Action) {
        let payload = a.payload.as_str().unwrap_or("").to_string();
        let text = match a.event {
            "drop-enter" => "Something is over the zone. Let go to drop it.".to_string(),
            "drop-leave" => "It left the zone.".to_string(),
            _ if payload.starts_with("drop:") => {
                // an image, decoded into a new picture with this name
                if let Some(img) = in_copy(ui, a.node, ".dropped") {
                    let _ = ui.set(img, "src", payload.clone());
                }
                format!("An image, shown as '{payload}'.")
            }
            _ => {
                let lines: Vec<&str> = payload.lines().take(4).collect();
                format!("Dropped:\n{}", lines.join("\n"))
            }
        };
        say(ui, a.node, &text);
    }

    /// Show language `code` in the whole UI (`en`: the markup's own text).
    fn set_language(&mut self, ui: &mut Ui, from: NodeId, code: &str) {
        if code == "en" {
            ui.clear_language();
            self.language_set = false;
        } else if let Err(e) = ui.load_language_file(code, &format!("lang/{code}.lang")) {
            say(ui, from, &e);
            return;
        } else {
            self.language_set = true;
        }
        if let Some(card) = in_copy(ui, from, ".lang-card") {
            let _ = ui.set(card, "dir", if code == "he" { "rtl" } else { "ltr" });
        }
    }

    fn load_sandbox(&mut self, ui: &mut Ui, container: NodeId, text: &str) {
        let policy = DocumentPolicy::untrusted().allow_action("page.hello", PayloadKind::None).badge("Not trusted");
        match ui.load_document(container, DocumentSource::Markup { text, base: None }, &policy) {
            Ok(()) => say(ui, container, "Loaded. Only 'page.hello' may reach the app."),
            Err(e) => say(ui, container, &e),
        }
    }

    /// Write the accessibility tree of each `.a11y-form` into the
    /// `.a11y-out` text next to it.
    fn read_tree(&mut self, ui: &mut Ui) {
        let tree = ui.accessibility_tree();
        for &form in &self.a11y_forms {
            let Some(out) = in_copy(ui, form, ".a11y-out") else { continue };
            let text = match &tree {
                None => "This build has no accessibility tree (the renderfi feature 'accessibility' is off).".to_string(),
                Some(tree) => match find(tree, form) {
                    Some(n) => {
                        let mut s = String::new();
                        access_lines(n, 0, &mut s);
                        s.trim_end().to_string()
                    }
                    None => "The form is not in the tree.".to_string(),
                },
            };
            let _ = ui.set(out, "text", text);
        }
    }
}

/// The node of the accessibility tree that stands for `node`.
fn find(n: &AccessNode, node: NodeId) -> Option<&AccessNode> {
    if n.node == node {
        return Some(n);
    }
    n.children.iter().find_map(|c| find(c, node))
}

/// One line per node, like `Ui::dump_accessibility` without the places:
/// the role, the name, the value and the state.
fn access_lines(n: &AccessNode, depth: usize, out: &mut String) {
    out.push_str(&"  ".repeat(depth));
    out.push_str(&n.role);
    if !n.name.is_empty() {
        out.push_str(&format!(" \"{}\"", n.name));
    }
    if let Some(v) = &n.value {
        out.push_str(&format!(" value=\"{v}\""));
    }
    if !n.description.is_empty() {
        out.push_str(&format!(" description=\"{}\"", n.description));
    }
    if let Some(c) = n.checked {
        out.push_str(if c { " checked" } else { " not checked" });
    }
    for (on, word) in [(n.focused, " focused"), (n.disabled, " disabled")] {
        if on {
            out.push_str(word);
        }
    }
    out.push('\n');
    for c in &n.children {
        access_lines(c, depth + 1, out);
    }
}

/// The rf-store demo: a list of tasks in a store, shown by two live
/// queries (open and done). A write changes only the rows it touches.
mod store {
    use renderfi::{Action, Ui};
    use rf_store::view::ListView;
    use rf_store::{FieldId, FieldKind, Filter, LiveQuery, Query, Schema, Store};

    const TITLES: [&str; 8] = ["Water the plants", "Write the report", "Call the bank", "Fix the bike", "Buy bread", "Book the trip", "Clean the desk", "Read a chapter"];

    pub struct StoreDemo {
        store: Store,
        done_field: FieldId,
        /// The live queries live while they are held.
        _queries: [LiveQuery; 2],
        lists: [ListView; 2],
        next: i64,
    }

    impl StoreDemo {
        pub fn new(ui: &mut Ui) -> StoreDemo {
            let schema = Schema::new("tasks").field("title", FieldKind::Text).field("done", FieldKind::Bool).field("act", FieldKind::Text);
            let done_field = schema.field_id("done").expect("the done field");
            let mut store = Store::new();
            store.define(schema).expect("a valid schema");
            let mut demo_store = StoreDemo::empty(store, done_field, ui);
            for _ in 0..3 {
                demo_store.add();
            }
            demo_store
        }

        fn empty(mut store: Store, done_field: FieldId, ui: &mut Ui) -> StoreDemo {
            let open = store.live(&Query::new("tasks").filter(Filter::eq("done", false))).expect("a valid query");
            let done = store.live(&Query::new("tasks").filter(Filter::eq("done", true))).expect("a valid query");
            let lists = [ListView::new(ui, &open, "store_open"), ListView::new(ui, &done, "store_done")];
            StoreDemo { store, done_field, _queries: [open, done], lists, next: 1 }
        }

        fn add(&mut self) {
            let key = self.next;
            self.next += 1;
            let title = TITLES[(key as usize - 1) % TITLES.len()];
            let _ = self.store.write(|tx| {
                tx.put("tasks", key, [("title", title.into()), ("done", false.into()), ("act", format!("store.toggle:{key}").into())]);
            });
        }

        pub fn handle(&mut self, _ui: &mut Ui, a: &Action) -> bool {
            let name = &*a.name;
            if let Some(key) = name.strip_prefix("store.toggle:").and_then(|k| k.parse::<i64>().ok()) {
                let done = self.store.get("tasks", &key.into()).is_some_and(|r| r.flag(self.done_field));
                let _ = self.store.write(|tx| {
                    tx.patch("tasks", key, [("done", (!done).into())]);
                });
                return true;
            }
            match name {
                "store.add" => self.add(),
                "store.clear" => {
                    let done: Vec<_> = self.store.select(&Query::new("tasks").filter(Filter::eq("done", true))).unwrap_or_default();
                    let _ = self.store.write(|tx| {
                        for r in &done {
                            tx.delete("tasks", r.key());
                        }
                    });
                }
                _ => return false,
            }
            true
        }

        /// Writes of other threads, then the rows that changed.
        pub fn frame(&mut self, ui: &mut Ui) -> bool {
            self.store.apply();
            let mut changed = false;
            for l in &mut self.lists {
                changed |= l.sync(ui);
            }
            changed
        }
    }
}

/// The rf-net demo: requests to a server in this program
/// (`MockTransport`), so no network is used. A real app makes the same
/// `Client` with `Client::new()`.
mod net {
    use super::say;
    use renderfi::{NodeId, Row, Ui};
    use rf_net::{Client, Fetch, Json, MockResponse, MockTransport};
    use std::time::Duration;

    pub struct NetDemo {
        client: Client,
        /// The request on its way, and the node that asked.
        pending: Option<(Fetch, NodeId, String)>,
    }

    impl NetDemo {
        pub fn new() -> NetDemo {
            // The answer comes after a short wait, as from a real server.
            // A browser cannot wait inside the program (the mock answers
            // there at once, in the same frame), so the web build has none.
            let wait = Duration::from_millis(if cfg!(target_arch = "wasm32") { 0 } else { 300 });
            let server = MockTransport::new();
            server.on("GET", "/api/planets", move |_| {
                let planet = |name: &str, moons: i64| Json::obj([("name", Json::from(name)), ("moons", Json::from(moons))]);
                MockResponse::json(&Json::arr([planet("Mercury", 0), planet("Venus", 0), planet("Earth", 1), planet("Mars", 2), planet("Jupiter", 95)])).pause(wait)
            });
            NetDemo { client: Client::with_transport(server).base_url("http://api.test/"), pending: None }
        }

        pub fn waiting(&self) -> bool {
            self.pending.is_some()
        }

        pub fn get(&mut self, ui: &mut Ui, from: NodeId, path: &str) {
            say(ui, from, &format!("GET {path} ..."));
            self.pending = Some((self.client.get(path), from, path.to_string()));
        }

        pub fn frame(&mut self, ui: &mut Ui) -> bool {
            let Some((fetch, from, path)) = &mut self.pending else { return false };
            let Some(result) = fetch.try_take() else { return false };
            let (from, path) = (*from, path.clone());
            self.pending = None;
            let line = match result {
                Err(e) => format!("GET {path}: {e}"),
                Ok(r) if !r.ok() => format!("GET {path}: {} {}", r.status, r.status_text),
                Ok(r) => match r.json() {
                    Err(e) => format!("GET {path}: {e}"),
                    Ok(json) => {
                        let rows: Vec<Row> = json
                            .items()
                            .iter()
                            .enumerate()
                            .map(|(i, p)| Row::new(i.to_string()).with("name", p.get("name").as_str().unwrap_or("").to_string()).with("moons", format!("{} moons", p.get("moons").as_f64().unwrap_or(0.0))))
                            .collect();
                        let n = rows.len();
                        ui.set_list("net_items", rows);
                        format!("GET {path}: {} {}, {n} items", r.status, r.status_text)
                    }
                },
            };
            say(ui, from, &line);
            true
        }
    }
}
