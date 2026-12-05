//! The showcase on a narrow screen (a phone, or a narrow window): the
//! list of demos is a drawer that the menu button opens, the code is
//! hidden (the Code button shows it as a sheet), nothing is wider than
//! the window, and the safe area is kept free. A wide window keeps the
//! desktop layout, also after it was narrow. The layout follows the
//! window's width only, never the platform.

use renderfi::{CssEnv, NodeId, PointerDevices, Rect, Ui};
use rf_testkit::{Driver, Golden, TestApp, crop, css, text};
use rf_widgets::drawer;
use rf_widgets::skin::{self, Scheme, Skin};
use showcase::Showcase;
use showcase::demos::DEMOS;

struct App(Showcase);

impl Driver for App {
    fn input(&mut self, ui: &mut Ui, event: renderfi::Input) -> Vec<renderfi::Action> {
        self.0.input(ui, event)
    }
    fn take(&mut self, ui: &mut Ui, actions: Vec<renderfi::Action>) -> Vec<renderfi::Action> {
        self.0.take(ui, actions)
    }
    fn frame(&mut self, ui: &mut Ui) -> bool {
        self.0.frame(ui)
    }
    fn wake_at(&self) -> Option<f64> {
        self.0.wake_at()
    }
}

/// An iPhone 15 (390 x 844 points) and a small Android phone.
const PHONE: (f32, f32) = (390.0, 844.0);
const SMALL: (f32, f32) = (360.0, 740.0);

fn open_at(skin: &str, scheme: Scheme, size: (f32, f32)) -> TestApp<App> {
    let mut ui = showcase::new_ui(Some(1));
    ui.set_time(0.0);
    let show = showcase::load_named(&mut ui, skin, scheme);
    let mut t = TestApp::new(ui, App(show), size);
    t.settle();
    t
}

/// A phone: a finger, the size of `size`.
fn phone(size: (f32, f32)) -> TestApp<App> {
    let mut t = open_at("default", Scheme::Dark, size);
    t.ui.set_pointer_devices(PointerDevices::TOUCH);
    t.settle();
    t
}

fn nav_open(t: &TestApp<App>) -> bool {
    drawer::is_open(&t.ui, t.ui.find("nav").unwrap())
}

fn parent(ui: &Ui, node: NodeId) -> Option<NodeId> {
    ui.context().node(node).and_then(|n| n.parent)
}

fn children(ui: &Ui, node: NodeId) -> Vec<NodeId> {
    ui.context().node(node).map(|n| n.children.clone()).unwrap_or_default()
}

/// The nodes of the app's shell that lie past the left or the right edge
/// of a window `width` wide. Inside a box that scrolls (the stage, the
/// list, the editors) only that box itself counts.
fn overflow(ui: &Ui, width: f32) -> Vec<String> {
    let mut out = Vec::new();
    let scrolls = ["stage", "list", "code"].map(|id| ui.find(id));
    let mut stack = vec![ui.context().root().unwrap()];
    while let Some(n) = stack.pop() {
        let Some(l) = ui.layout(n) else { continue };
        let r = ui.screen_rect(n).unwrap_or(l.rect);
        if r.width > 0.0 && r.height > 0.0 && (r.x < -0.5 || r.x + r.width > width + 0.5) {
            out.push(format!("{} at x {} to {}", ui.describe(n), r.x, r.x + r.width));
        }
        if !scrolls.contains(&Some(n)) {
            stack.extend(children(ui, n));
        }
    }
    out
}

#[test]
fn a_phone_gets_the_drawer_and_no_code() {
    for size in [PHONE, SMALL] {
        let mut t = phone(size);
        assert!(t.app.0.is_narrow(), "{size:?} is narrow");
        // the header: the menu button and the title; the list, the code,
        // the skin switch and the frame rate are not on the screen
        t.expect(css("#menu")).visible();
        t.expect(css("#bar .title")).visible();
        for hidden in ["#side", "#code", "#code-handle", "#perf", "#tagline", "#skin", "#skin-pick", "#dark", "#speed", "#stress", "#profiler"] {
            assert!(!t.is_visible(&css(hidden)), "{size:?}: {hidden} shows");
        }
        // the demo takes the whole width
        let stage = t.rect(&css("#stage"));
        assert_eq!((stage.x, stage.width), (0.0, size.0), "{size:?}: the stage");
        let problems = overflow(&t.ui, size.0);
        assert!(problems.is_empty(), "{size:?}: {problems:#?}");
        // a finger's targets are 44 px
        for id in ["#menu", "#replay", "#reset", "#code-show"] {
            let r = t.rect(&css(id));
            assert!(r.width >= 44.0 && r.height >= 44.0, "{size:?}: {id} is {}x{}", r.width, r.height);
        }

        // the menu button opens the drawer with the list
        t.click(css("#menu"));
        t.advance(0.5);
        assert!(nav_open(&t), "{size:?}: the menu opens the list");
        t.expect(css("#side")).visible();
        t.expect(css("#filter")).visible();
        t.expect(css("#skin-pick")).visible();
        t.expect(css("#dark")).visible();
        let nav = t.rect(&css("#nav"));
        assert!(nav.x >= -0.5 && nav.x + nav.width <= size.0 + 0.5, "{size:?}: the drawer is in the window: {nav:?}");
        let problems = overflow(&t.ui, size.0);
        assert!(problems.is_empty(), "{size:?}: open: {problems:#?}");
        for row in t.ui.select("#list demo-link").unwrap().into_iter().filter(|&r| !t.ui.has_class(r, "group")).take(8) {
            let h = t.ui.layout(row).unwrap().rect.height;
            assert!(h >= 44.0, "{size:?}: a row of the list is {h} high");
        }
        // choosing a demo closes the drawer and shows that demo
        let pick = &DEMOS[2];
        t.click(text(pick.title).within(css("#list")));
        t.advance(0.5);
        assert!(!nav_open(&t), "{size:?}: a choice closes the drawer");
        assert_eq!(t.app.0.current(), 2, "{size:?}: the chosen demo is open");
        t.advance(0.5);
        assert!(!t.is_visible(&css("#side")), "{size:?}: the list has gone");

        // a tap on the backdrop, Escape and a swipe close it too
        for how in ["backdrop", "escape", "swipe"] {
            t.click(css("#menu"));
            t.advance(0.5);
            assert!(nav_open(&t), "{size:?}: opens again ({how})");
            match how {
                "backdrop" => drop(t.click((size.0 - 12.0, size.1 / 2.0))),
                "escape" => drop(t.press("Escape")),
                _ => drop(t.touch_drag_by(css("#nav-head"), -220.0, 0.0)),
            }
            t.advance(0.5);
            assert!(!nav_open(&t), "{size:?}: {how} closes the drawer");
        }

        // the Code button shows the code as a sheet over the whole window
        t.click(css("#code-show"));
        t.advance(0.3);
        t.expect(css("#code")).visible();
        t.expect(css("#css-editor")).visible();
        let code = t.rect(&css("#code"));
        assert_eq!((code.x, code.y, code.width, code.height), (0.0, 0.0, size.0, size.1), "{size:?}: the sheet");
        t.click(css("#code-close"));
        t.advance(0.3);
        assert!(!t.is_visible(&css("#code")), "{size:?}: the sheet closes");
        assert!(t.ui.take_warnings().is_empty());
    }
}

/// A phone's notch and home bar: the header, the drawer and the stage keep
/// out of them.
#[test]
fn the_safe_area_is_kept_free() {
    let mut t = phone(PHONE);
    let (top, bottom, side) = (47.0, 34.0, 0.0);
    t.ui.set_css_env(CssEnv { safe_area: [top, side, bottom, side], ..Default::default() });
    t.settle();
    let menu = t.rect(&css("#menu"));
    assert!(menu.y >= top, "the menu button is under the notch: {menu:?}");
    let stage = t.ui.layout(t.ui.find("stage").unwrap()).unwrap();
    assert_eq!(stage.content.y + stage.content.height, stage.rect.y + stage.rect.height - bottom, "the stage keeps the home bar free");
    t.click(css("#menu"));
    t.advance(0.5);
    let head = t.rect(&css("#nav-head"));
    assert!(head.y >= top, "the drawer's head is under the notch: {head:?}");
    let look = t.rect(&css("#nav-look"));
    assert!(look.y + look.height <= PHONE.1 - bottom + 0.5, "the skin switch is on the home bar: {look:?}");
}

/// The rects of the shell's parts, to compare.
fn shell(t: &TestApp<App>) -> Vec<(&'static str, Option<Rect>)> {
    ["bar", "menu", "tagline", "perf", "skin", "copycss", "dark", "side", "filter", "list", "main", "tools", "stage", "code-handle", "code", "status"]
        .into_iter()
        .map(|id| (id, t.ui.find(id).and_then(|n| t.ui.layout(n)).map(|l| l.rect)))
        .collect()
}

#[test]
fn a_wide_window_keeps_the_desktop_layout() {
    let mut t = open_at("default", Scheme::Dark, showcase::SIZE);
    assert!(!t.app.0.is_narrow());
    assert!(!t.is_visible(&css("#menu")));
    assert!(!t.is_visible(&css("#code-show")));
    t.expect(css("#side")).visible();
    t.expect(css("#code")).visible();
    t.expect(css("#skin")).visible();
    let side = t.rect(&css("#side"));
    assert_eq!((side.x, side.width), (0.0, 220.0));
    let stage = t.rect(&css("#stage"));
    // (the goldens of the demos are drawn at this place)
    assert_eq!((stage.x, stage.y), (220.0, 81.0));
    let before = shell(&t);
    let body = t.ui.find("body").unwrap();
    let bar = t.ui.find("bar").unwrap();
    let (kids_body, kids_bar) = (children(&t.ui, body), children(&t.ui, bar));

    // narrow, with the drawer open, then wide again: all is back
    t.set_size(PHONE.0, PHONE.1);
    t.settle();
    assert!(t.app.0.is_narrow());
    t.click(css("#code-show"));
    let nav = t.ui.find("nav").unwrap();
    t.app.0.widgets.set_drawer_open(&mut t.ui, nav, true).unwrap();
    t.advance(0.5);
    t.set_size(showcase::SIZE.0, showcase::SIZE.1);
    t.settle();
    t.advance(0.5);
    assert!(!t.app.0.is_narrow());
    assert!(!nav_open(&t), "a wide window closes the drawer");
    assert_eq!(children(&t.ui, body), kids_body, "the list is back in its place");
    assert_eq!(children(&t.ui, bar), kids_bar, "the header has its controls back");
    assert_eq!(parent(&t.ui, t.ui.find("side").unwrap()), Some(body));
    assert_eq!(shell(&t), before, "the desktop layout is as before");
    assert!(!t.ui.has_class(t.ui.find("main").unwrap(), "sheet"));
    // a narrow window on the desktop gets the phone layout too (no platform test)
    t.set_size(700.0, 600.0);
    t.settle();
    assert!(t.app.0.is_narrow());
    assert!(t.is_visible(&css("#menu")));
}

/// A text of the nodes at and below `node`: type, id or classes, place.
/// The rows of the list and the count of the demos are left out, so a
/// new demo does not change it.
fn shell_text(ui: &Ui, node: NodeId, depth: usize, out: &mut String) {
    use std::fmt::Write;
    let Some(l) = ui.layout(node) else { return };
    if l.rect.width == 0.0 && l.rect.height == 0.0 {
        return; // (display: none)
    }
    let id = ui.get(node, "id").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    let class = ui.get(node, "class").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    if class.contains("small") && depth > 0 && id.is_empty() {
        return; // (the count of the demos)
    }
    let ctx = ui.context();
    let ty = ctx.node(node).and_then(|n| ctx.registry().get(n.ty)).and_then(|t| ctx.atom_name(t.name)).map_or("?".to_string(), |n| n.to_string());
    let r = ui.screen_rect(node).unwrap_or(l.rect);
    let _ = writeln!(out, "{:indent$}{ty}#{id}.{class} {:.0} {:.0} {:.0}x{:.0}", "", r.x, r.y, r.width, r.height, indent = depth * 2);
    if ["stage", "list", "code"].contains(&id.as_str()) {
        return;
    }
    for k in ui.context().node(node).map(|n| n.children.clone()).unwrap_or_default() {
        shell_text(ui, k, depth + 1, out);
    }
}

fn union(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Rect { x, y, width: (a.x + a.width).max(b.x + b.width) - x, height: (a.y + a.height).max(b.y + b.height) - y }
}

/// Goldens of the phone layout in every skin, dark and light: the header
/// with the demo's bar, and the open drawer (the list filtered to the
/// spinner, above the count of the demos). Pictures at the density of a
/// phone (3) are saved in out/showcase/phone for people to look at.
#[test]
fn phone_golden_frames() {
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let golden = Golden::new(here.join("tests/golden"), here.join("../../out/golden/showcase"));
    let pictures = here.join("../../out/showcase/phone");
    let _ = std::fs::create_dir_all(&pictures);
    for skin in Skin::ALL {
        for scheme in [Scheme::Dark, Scheme::Light] {
            let name = format!("{}-{scheme:?}", skin.name()).to_lowercase();
            let mut t = open_at(skin.name(), scheme, PHONE);
            t.ui.set_pointer_devices(PointerDevices::TOUCH);
            t.settle();
            t.advance(1.0);
            let mut dump = String::new();
            for id in ["bar", "tools"] {
                shell_text(&t.ui, t.ui.find(id).unwrap(), 0, &mut dump);
            }
            let top = union(t.rect(&css("#bar")), t.rect(&css("#tools")));
            let shot = t.screenshot();
            golden.check(&format!("phone-{name}")).text("txt", &dump).hash(&crop(&shot, top)).finish();
            let _ = t.ui.render(PHONE.0 as u32, PHONE.1 as u32, 3.0).save(&pictures.join(format!("{name}.png")));

            t.click(css("#menu"));
            t.advance(1.0);
            t.fill(css("#filter"), "spinner");
            t.advance(1.0);
            let mut dump = String::new();
            shell_text(&t.ui, t.ui.find("nav").unwrap(), 0, &mut dump);
            let (nav, list) = (t.rect(&css("#nav")), t.rect(&css("#list")));
            let shot = t.screenshot();
            let above_count = Rect { height: list.y + list.height - nav.y, ..nav };
            golden.check(&format!("phone-nav-{name}")).text("txt", &dump).hash(&crop(&shot, above_count)).finish();
            let _ = t.ui.render(PHONE.0 as u32, PHONE.1 as u32, 3.0).save(&pictures.join(format!("{name}-nav.png")));
            t.fill(css("#filter"), "");
            t.advance(0.5);
            let _ = t.ui.render(PHONE.0 as u32, PHONE.1 as u32, 3.0).save(&pictures.join(format!("{name}-nav-all.png")));
        }
    }
}

/// Every demo on a small phone: pictures for people to look at
/// (out/showcase/phone/demos), and the demos whose stage is wider than
/// the window (they scroll sideways in the stage) are listed.
#[test]
fn every_demo_on_a_phone() {
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let pictures = here.join("../../out/showcase/phone/demos");
    let _ = std::fs::create_dir_all(&pictures);
    let mut t = phone(SMALL);
    let mut wide = Vec::new();
    for (i, d) in DEMOS.iter().enumerate() {
        t.app.0.open(&mut t.ui, i);
        t.frame();
        t.advance(1.0);
        let problems = overflow(&t.ui, SMALL.0);
        assert!(problems.is_empty(), "{}: {problems:#?}", d.id);
        let stage = t.ui.layout(t.ui.find("stage").unwrap()).unwrap();
        if stage.content_size.0 > stage.rect.width + 0.5 {
            wide.push(format!("{} ({:.0} px)", d.id, stage.content_size.0));
        }
        let _ = t.ui.render(SMALL.0 as u32, SMALL.1 as u32, 2.0).save(&pictures.join(format!("{}.png", d.id.replace('/', "-"))));
    }
    println!("demos wider than {} px: {wide:#?}", SMALL.0);
}

/// The keyboard of a phone (300 px high) and its slide.
const KEYBOARD: [f32; 4] = [0.0, PHONE.1 - 300.0, PHONE.0, 300.0];
const SLIDE: renderfi::KeyboardSlide = renderfi::KeyboardSlide { seconds: 0.25, curve: renderfi::KeyboardSlide::IOS_CURVE };

/// Frames of 1/60 s for `seconds`.
fn run(t: &mut TestApp<App>, seconds: f64) {
    for _ in 0..(seconds * 60.0).ceil() as usize {
        t.advance(1.0 / 60.0);
    }
}

/// The bottom of a node on the screen.
fn bottom(t: &TestApp<App>, node: NodeId) -> f32 {
    let r = t.ui.screen_rect(node).unwrap();
    r.y + r.height
}

/// A field low in a demo comes above the keyboard when the keyboard
/// shows, and so does the next one the focus goes to: the core does it
/// for the stage (a scroll container), the showcase has no code for it.
#[test]
fn a_field_low_on_the_page_comes_above_the_keyboard() {
    let mut t = phone(PHONE);
    let i = showcase::demos::find("input/autofill").unwrap();
    t.app.0.open(&mut t.ui, i);
    run(&mut t, 0.5);
    let top = KEYBOARD[1] - renderfi::KEYBOARD_MARGIN + 0.5;
    // the fields that the keyboard would cover, in the window
    let low: Vec<NodeId> = t.ui.select(".copy input").unwrap().into_iter().filter(|&n| t.ui.screen_rect(n).is_some_and(|r| r.y > KEYBOARD[1] && r.y + r.height < PHONE.1)).collect();
    assert!(!low.is_empty(), "the demo has a field low on the page");
    t.ui.focus(Some(low[0]));
    run(&mut t, 0.1);
    t.ui.set_css_env(renderfi::CssEnv { keyboard: Some(KEYBOARD), keyboard_slide: SLIDE, ..t.ui.css_env() });
    run(&mut t, 0.5);
    assert!(bottom(&t, low[0]) <= top, "the field is above the keyboard: {}", bottom(&t, low[0]));
    // a field further down: above the keyboard too
    let next = *t.ui.select(".copy input").unwrap().iter().rev().find(|&&n| bottom(&t, n) > top).expect("a field under the keyboard");
    t.ui.focus(Some(next));
    run(&mut t, 0.6);
    assert!(bottom(&t, next) <= top, "the next field is above the keyboard: {}", bottom(&t, next));
    // the keyboard goes: the room past the end of the stage (the last
    // field needed it) goes with the keyboard's slide, with no jump
    let stage = t.ui.find("stage").unwrap();
    let mut at = vec![t.ui.scroll_offset(stage).1];
    t.ui.set_css_env(renderfi::CssEnv { keyboard: None, ..t.ui.css_env() });
    for _ in 0..30 {
        t.advance(1.0 / 60.0);
        at.push(t.ui.scroll_offset(stage).1);
    }
    assert!(at.windows(2).all(|w| w[1] <= w[0] + 0.01), "it moves one way: {at:?}");
    let biggest = at.windows(2).map(|w| w[0] - w[1]).fold(0.0, f32::max);
    assert!(biggest < (at[0] - at[at.len() - 1]).max(1.0) * 0.5, "no jump: {at:?}");
}

/// The drawer opens at the open demo: its row shows in the list, and it
/// has the focus.
#[test]
fn the_drawer_shows_the_open_demo() {
    let mut t = phone(PHONE);
    let far = DEMOS.len() - 3;
    t.app.0.open(&mut t.ui, far);
    t.advance(0.5);
    for _ in 0..2 {
        t.click(css("#menu"));
        t.advance(0.5);
        assert!(nav_open(&t));
        let row = t.ui.select("#list demo-link.on").unwrap()[0];
        let (r, list) = (t.ui.screen_rect(row).unwrap(), t.rect(&css("#list")));
        assert!(r.y >= list.y - 0.5 && r.y + r.height <= list.y + list.height + 0.5, "the row of the open demo shows: {r:?} in {list:?}");
        assert_eq!(t.ui.focused(), Some(row), "the row has the focus");
        t.press("Escape");
        t.advance(0.5);
        assert!(!nav_open(&t));
    }
}

/// In Liquid Glass the drawer is glass. Its texts, the row of the open
/// demo (the selection) too, are readable at every clarity of the glass,
/// dark and light: 3:1 at least.
#[test]
fn the_drawer_is_readable_on_liquid_glass() {
    let min = rf_testkit::Contrast { body: 3.0, large: 3.0, large_size: 24.0, faded: 0.6 };
    let mut bad = Vec::new();
    for clarity in [0.0, 0.5, 0.7, 1.0] {
        for scheme in [Scheme::Dark, Scheme::Light] {
            let mut t = open_at(Skin::LiquidGlass.name(), scheme, PHONE);
            t.ui.set_pointer_devices(PointerDevices::TOUCH);
            assert!(skin::set_setting(&mut t.ui, skin::Setting::GlassClarity, clarity));
            t.settle();
            t.click(css("#menu"));
            t.advance(0.5);
            assert!(nav_open(&t));
            let nav = t.ui.find("nav").unwrap();
            assert!(!t.ui.select("#nav demo-link.on").unwrap().is_empty(), "the open demo's row is in the drawer");
            for l in rf_testkit::low_contrast(&mut t.ui, min) {
                if l.node.is_some_and(|n| t.ui.context().tree().is_ancestor(nav, n)) {
                    bad.push(format!("{} at clarity {clarity}: {l}", scheme.class()));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{} texts in the drawer are hard to read:\n{}", bad.len(), bad.join("\n"));
}
