//! The real widgets of the two Liquid Glass demos in the real window loop
//! (`rf_app::turn` on the headless platform), with input as the backends
//! send it, and the Liquid Glass skin:
//!
//! - the phone of "Liquid Glass": every tab shows its page and its
//!   capsule moves there, longer on the way (its front edge leads); the
//!   search field takes typing with a caret; the + button opens a sheet of
//!   glass that comes and goes by bending the light; a scroll of the page
//!   down makes the bar small (a scroll-state container query) and a
//!   scroll up brings it back;
//! - "Liquid Glass next to iOS": every tab of both tab bars shows its page,
//!   every search field takes typing with a caret, and the round button
//!   turns the filter on and off.
//!
//! `pictures_of_the_moving_glass` (ignored, run by hand) draws strips of
//! frames to look at: out/liquid-motion-<what>-<dark|light>.png, one frame
//! per turn of the loop at 1x, by Vulkan (the CPU when the machine has no
//! device). Never compared, never committed:
//! `cargo test --release -p showcase --test liquid_motion -- --ignored`.
use renderfi::NodeId;
use rf_app::{App as _, Flow};
use rf_platform as pf;
use rf_widgets::skin::Scheme;
use std::time::Duration;

const DISPLAY: Duration = Duration::from_micros(16667);
const NONE: pf::Modifiers = pf::Modifiers { shift: false, ctrl: false, alt: false, logo: false };

struct T {
    platform: pf::Platform,
    app: showcase::app::App,
}

impl T {
    /// A demo with the Liquid Glass skin, and a low code panel: room for
    /// the demo on the stage.
    fn open(demo: &str, scheme: Scheme) -> T {
        let mut platform = pf::Platform::headless();
        platform.set_virtual_clock(DISPLAY);
        let mut app = showcase::app::App::new();
        app.init(&mut platform).expect("a headless window");
        let mut t = T { platform, app };
        t.turns(10);
        let demo = showcase::demos::find(demo).unwrap();
        let stage = &mut t.app.window().ui;
        stage.show.open(&mut stage.ui, demo);
        assert!(stage.show.set_skin(&mut stage.ui, "liquid-glass", scheme));
        let code = t.ui().find("code").unwrap();
        t.ui().set(code, "height", 60.0).unwrap();
        t.turns(40);
        let problems = t.app.window().ui.show.problems().to_vec();
        assert!(problems.is_empty(), "{problems:?}");
        t
    }

    fn turns(&mut self, n: usize) {
        for _ in 0..n {
            self.platform.advance_clock(DISPLAY);
            assert_eq!(rf_app::turn(&mut self.app, &mut self.platform, Some(Duration::ZERO)), Flow::Continue);
        }
    }

    fn send(&mut self, events: impl IntoIterator<Item = pf::Event>) {
        for e in events {
            self.platform.inject(e);
        }
    }

    fn window(&mut self) -> pf::WindowId {
        self.app.window().id()
    }

    fn ui(&mut self) -> &mut renderfi::Ui {
        &mut self.app.window().ui.ui
    }

    fn all(&mut self, selector: &str) -> Vec<NodeId> {
        self.ui().select(&format!("#stage {selector}")).unwrap()
    }

    fn one(&mut self, selector: &str) -> NodeId {
        *self.all(selector).first().unwrap_or_else(|| panic!("no {selector}"))
    }

    fn middle(&mut self, node: NodeId) -> (f32, f32) {
        let r = self.ui().screen_rect(node).unwrap();
        (r.x + r.width / 2.0, r.y + r.height / 2.0)
    }

    /// (x, width) on the screen.
    fn span(&mut self, node: NodeId) -> (f32, f32) {
        let r = self.ui().screen_rect(node).unwrap();
        (r.x, r.width)
    }

    fn mouse(&mut self, (x, y): (f32, f32), pressed: Option<bool>) {
        let window = self.window();
        self.send([pf::Event::PointerMoved { window, x, y }]);
        if let Some(pressed) = pressed {
            self.send([pf::Event::PointerButton { window, x, y, button: pf::MouseButton::Left, pressed, mods: NONE }]);
        }
    }

    /// A click in the middle of a node, which must be the node the
    /// pointer hits there (or inside it).
    fn click(&mut self, node: NodeId) {
        // (the lower scenes of a demo may be below the stage's view)
        self.ui().scroll_into_view(node, renderfi::ScrollIntoView::default());
        self.turns(2);
        let at = self.middle(node);
        let hit = self.ui().hit_test(at.0, at.1);
        let ui = &self.app.window().ui.ui;
        assert!(std::iter::successors(hit, |&n| ui.context().node(n).and_then(|n| n.parent)).any(|n| n == node), "{} is not on top at {at:?}", rf_testkit::describe(ui, node));
        self.mouse(at, Some(true));
        self.turns(1);
        self.mouse(at, Some(false));
        self.turns(1);
    }

    fn type_text(&mut self, text: &str) {
        let window = self.window();
        self.send([pf::Event::Text { window, text: text.to_string() }]);
        self.turns(2);
    }

    fn wheel(&mut self, at: (f32, f32), dy: f32) {
        let window = self.window();
        self.mouse(at, None);
        self.send([pf::Event::Wheel { window, dx: 0.0, dy, mods: NONE, source: pf::WheelSource::Unknown }]);
    }

    fn has(&mut self, node: NodeId, class: &str) -> bool {
        self.ui().has_class(node, class)
    }

    fn active(&mut self, tabs: NodeId) -> i64 {
        match self.ui().get(tabs, "active") {
            Ok(renderfi::Value::Int(i)) => i,
            other => panic!("active: {other:?}"),
        }
    }

    fn shown(&mut self, node: NodeId) -> bool {
        self.ui().is_displayed(node)
    }

    /// The parts of tabs: the tab buttons and the indicator.
    fn tab_parts(&mut self, tabs: NodeId) -> (Vec<NodeId>, NodeId) {
        let ui = self.ui();
        let strip = ui.context().node(tabs).unwrap().children[0];
        let list = ui.context().node(strip).unwrap().children[1];
        let mut kids = ui.context().node(list).unwrap().children.clone();
        let ind = kids.pop().unwrap();
        (kids, ind)
    }

    /// The pages of tabs.
    fn pages(&mut self, tabs: NodeId) -> Vec<NodeId> {
        let ui = self.ui();
        let tab = ui.context().registry().find(ui.context().intern("tab")).unwrap();
        ui.context().node(tabs).unwrap().children.iter().copied().filter(|&c| ui.context().node(c).is_some_and(|n| n.ty == tab)).collect()
    }

    /// A tap on each tab of `tabs`, last to first: the tab's page shows,
    /// the others not, and the capsule ends on the tab.
    fn tap_every_tab(&mut self, tabs: NodeId, what: &str) {
        let (buttons, ind) = self.tab_parts(tabs);
        let pages = self.pages(tabs);
        assert_eq!(buttons.len(), pages.len());
        for i in (0..buttons.len()).rev() {
            self.click(buttons[i]);
            self.turns(50);
            assert_eq!(self.active(tabs), i as i64, "{what}: tab {i}");
            for (k, &p) in pages.iter().enumerate() {
                assert_eq!(self.shown(p), k == i, "{what}: tab {i} shows page {k}?");
            }
            let (now, to) = (self.span(ind), self.span(buttons[i]));
            assert!((now.0 - to.0).abs() < 0.5 && (now.1 - to.1).abs() < 0.5, "{what}: the capsule is on tab {i}: {now:?} {to:?}");
        }
    }

    /// Click a search field, type, check its text and the caret at its end.
    fn type_into(&mut self, field: NodeId, text: &str, what: &str) {
        let input = self.ui().context().node(field).unwrap().children[1];
        self.click(input);
        self.type_text(text);
        assert_eq!(rf_widgets::search::text(&self.app.window().ui.ui, field), text, "{what}: the field has the text");
        let caret = self.ui().selection();
        assert_eq!(caret, Some((input, text.len(), text.len())), "{what}: the caret is after the text");
    }
}

/// The phone of the Liquid Glass demo: its tab bar, its search field, its
/// + button and the bar that gets small while the page scrolls down.
#[test]
fn the_phone_of_the_liquid_glass_demo_works_like_ios() {
    let mut t = T::open("effects/liquid-glass", Scheme::Dark);
    let tabs = t.one(".phone tabs");
    let (buttons, ind) = t.tab_parts(tabs);
    assert_eq!(buttons.len(), 4, "Feed, Saved, News, Send");
    let phone = t.one(".phone");
    let r = t.ui().screen_rect(phone).unwrap();
    assert!(r.y + r.height <= 820.0 - 60.0, "the phone is on the stage: {r:?}");
    let strip = t.one(".phone tab-strip");
    let (sx, sw) = t.span(strip);
    assert!((sx + sw / 2.0 - (r.x + r.width / 2.0)).abs() < 1.0 && sw < r.width, "the bar is in the middle of the phone: {sx} {sw} {r:?}");
    // a tap on Saved: the capsule stretches on the way, then settles
    let rest = t.span(ind);
    t.click(buttons[1]);
    let mut widths = Vec::new();
    for _ in 0..40 {
        t.turns(1);
        widths.push(t.span(ind).1);
    }
    assert!(!t.has(ind, "lifted"), "a tap does not lift the capsule");
    assert!(t.has(ind, "forward"), "it went right");
    let most = widths.iter().copied().fold(0.0, f32::max);
    assert!(most > rest.1 + 6.0, "it stretches on the way: {widths:?}");
    // every tab
    t.tap_every_tab(tabs, "the phone");
    // the search field takes text, with a caret
    let field = t.one(".phone search-field");
    t.type_into(field, "glass", "the phone's search field");
    // the + button opens the sheet: its glass grows in; Post closes it
    let add = t.one(".phone .add");
    t.click(add);
    let sheet = t.one(".phone .compose");
    let mut presences = Vec::new();
    for _ in 0..20 {
        t.turns(1);
        let w = t.ui().screen_rect(sheet).unwrap().width;
        let (list, _) = t.ui().prepare_frame(1280.0, 820.0);
        let p = list.flatten().cmds.iter().find_map(|c| match c {
            rf_render::Cmd::Glass(g) if (g.shapes[0].rect.width - w).abs() < 40.0 && g.shapes[0].rect.height > 80.0 => Some(g.presence),
            _ => None,
        });
        presences.push(p.unwrap_or(0.0));
    }
    assert!(t.has(add, "on"));
    assert!(presences[0] < 0.7 && presences.windows(2).all(|w| w[1] >= w[0] - 1e-6) && *presences.last().unwrap() == 1.0, "the sheet materializes: {presences:?}");
    let post = t.one(".phone .compose .send");
    t.click(post);
    t.turns(30);
    assert!(t.all(".phone .compose").is_empty(), "the sheet went");
    assert!(!t.has(add, "on"));
    // scroll the page down: the bar gets small; up: it is whole again
    t.click(buttons[0]);
    t.turns(40);
    let whole = t.span(strip).1;
    let screen = t.one(".phone .screen");
    let over = t.middle(screen);
    t.wheel(over, 120.0);
    t.turns(40);
    let small = t.span(strip).1;
    assert!(small < whole * 0.6, "the bar folds while the page scrolls down: {whole} to {small}");
    let (bar, scr) = (t.ui().screen_rect(strip).unwrap(), t.ui().screen_rect(screen).unwrap());
    assert!((scr.y + scr.height) - (bar.y + bar.height / 2.0) < 60.0, "the bar stays at the bottom of the screen: {bar:?} in {scr:?}");
    t.wheel(over, -60.0);
    t.turns(40);
    let back = t.span(strip).1;
    assert!((back - whole).abs() < 1.0, "a scroll up brings it back: {back} of {whole}");
}

/// Liquid Glass next to iOS: both tab bars, the six search fields and the
/// round buttons work.
#[test]
fn the_controls_next_to_ios_are_real() {
    for scheme in [Scheme::Dark, Scheme::Light] {
        let mut t = T::open("effects/glass-reference", scheme);
        let all_tabs = t.all(".nav");
        assert_eq!(all_tabs.len(), 2, "a light and a dark tab bar");
        for (k, tabs) in all_tabs.into_iter().enumerate() {
            t.tap_every_tab(tabs, &format!("tab bar {k} {scheme:?}"));
        }
        let fields = t.all("search-field");
        assert_eq!(fields.len(), 6, "a search field in each scene");
        for (k, field) in fields.into_iter().enumerate() {
            t.type_into(field, &format!("sky {k}"), &format!("search field {k} {scheme:?}"));
        }
        // the round button turns the filter on in every scene, and off again
        let scenes = t.all(".tint-scene");
        let button = t.one(".round-button");
        t.click(button);
        t.turns(10);
        assert!(scenes.iter().all(|&s| t.app.window().ui.ui.has_class(s, "filtered")), "the filter is on");
        assert!(t.has(button, "on"));
        t.click(button);
        t.turns(10);
        assert!(scenes.iter().all(|&s| !t.app.window().ui.ui.has_class(s, "filtered")), "the filter is off");
    }
}

/// Strips of frames to look at (see the top of the file).
#[test]
#[ignore]
fn pictures_of_the_moving_glass() {
    let mut gpu = rf_vulkan::VulkanRenderer::new(&rf_vulkan::VulkanOptions::default()).ok();
    if gpu.is_none() {
        eprintln!("NOTE: no Vulkan device: the CPU draws");
    }
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../out");
    std::fs::create_dir_all(&out).unwrap();
    for (scheme, side) in [(Scheme::Dark, "dark"), (Scheme::Light, "light")] {
        let mut t = T::open("effects/liquid-glass", scheme);
        let phone = t.one(".phone");
        let r = t.ui().screen_rect(phone).unwrap();
        // the lower part of the phone: the bar and the page above it
        let low = (r.x as u32, (r.y + r.height - 250.0).max(0.0) as u32, r.width as u32, 250u32);
        let whole = (r.x as u32, r.y as u32, r.width as u32, r.height as u32);
        let tabs = t.one(".phone tabs");
        let (buttons, _) = t.tab_parts(tabs);
        let mut shots: Vec<renderfi::Surface> = Vec::new();
        let shoot = |t: &mut T, shots: &mut Vec<renderfi::Surface>, gpu: &mut Option<rf_vulkan::VulkanRenderer>, c: (u32, u32, u32, u32)| shots.push(cut(&picture(t, gpu), c));
        // a tap on News: 14 frames, then one on Feed: 14 frames
        for target in [2, 0] {
            let at = t.middle(buttons[target]);
            t.mouse(at, Some(true));
            t.turns(1);
            shoot(&mut t, &mut shots, &mut gpu, low);
            t.mouse(at, Some(false));
            for _ in 0..13 {
                t.turns(1);
                shoot(&mut t, &mut shots, &mut gpu, low);
            }
            t.turns(40);
        }
        sheet(&shots, 7).save(&out.join(format!("liquid-motion-tap-{side}.png"))).unwrap();
        // typing in the search field, the + sheet coming and going: the whole phone
        shots.clear();
        let field = t.one(".phone search-field");
        let input = t.ui().context().node(field).unwrap().children[1];
        t.click(input);
        for word in ["g", "l", "a", "s", "s"] {
            t.type_text(word);
            shoot(&mut t, &mut shots, &mut gpu, whole);
        }
        let add = t.one(".phone .add");
        let at = t.middle(add);
        t.mouse(at, Some(true));
        t.turns(1);
        shoot(&mut t, &mut shots, &mut gpu, whole);
        t.mouse(at, Some(false));
        for _ in 0..8 {
            t.turns(2);
            shoot(&mut t, &mut shots, &mut gpu, whole);
        }
        t.click(add);
        for _ in 0..4 {
            t.turns(2);
            shoot(&mut t, &mut shots, &mut gpu, whole);
        }
        sheet(&shots, 6).save(&out.join(format!("liquid-motion-type-{side}.png"))).unwrap();
        // the page scrolls down, then up: the whole phone, 12 frames
        shots.clear();
        let screen = t.one(".phone .screen");
        let over = t.middle(screen);
        shoot(&mut t, &mut shots, &mut gpu, whole);
        t.wheel(over, 120.0);
        for k in 0..6 {
            t.turns(if k == 0 { 1 } else { 3 });
            shoot(&mut t, &mut shots, &mut gpu, whole);
        }
        t.wheel(over, -60.0);
        for k in 0..5 {
            t.turns(if k == 0 { 1 } else { 3 });
            shoot(&mut t, &mut shots, &mut gpu, whole);
        }
        sheet(&shots, 6).save(&out.join(format!("liquid-motion-scroll-{side}.png"))).unwrap();
        // Liquid Glass next to iOS: a tap on the third tab of the first bar, then
        // typing in a search field and a press of the round button
        let mut t = T::open("effects/glass-reference", scheme);
        shots.clear();
        let tabs = t.one(".nav");
        let scene = t.one(".nav-scene");
        let s = t.ui().screen_rect(scene).unwrap();
        let cut_scene = (s.x as u32, s.y as u32, s.width as u32, s.height as u32);
        let (buttons, _) = t.tab_parts(tabs);
        let at = t.middle(buttons[2]);
        t.mouse(at, Some(true));
        t.turns(1);
        shoot(&mut t, &mut shots, &mut gpu, cut_scene);
        t.mouse(at, Some(false));
        for _ in 0..13 {
            t.turns(1);
            shoot(&mut t, &mut shots, &mut gpu, cut_scene);
        }
        sheet(&shots, 7).save(&out.join(format!("glass-reference-tap-{side}.png"))).unwrap();
        shots.clear();
        let tint = t.all(".tint-scene")[2];
        let s = t.ui().screen_rect(tint).unwrap();
        let cut_tint = (s.x as u32, s.y as u32, s.width as u32, s.height as u32);
        let field = t.all("search-field")[2];
        let input = t.ui().context().node(field).unwrap().children[1];
        t.click(input);
        for word in ["A", "r", "c", "h"] {
            t.type_text(word);
            shoot(&mut t, &mut shots, &mut gpu, cut_tint);
        }
        let button = t.all(".round-button")[2];
        let at = t.middle(button);
        t.mouse(at, Some(true));
        for _ in 0..4 {
            t.turns(2);
            shoot(&mut t, &mut shots, &mut gpu, cut_tint);
        }
        t.mouse(at, Some(false));
        for _ in 0..6 {
            t.turns(3);
            shoot(&mut t, &mut shots, &mut gpu, cut_tint);
        }
        sheet(&shots, 7).save(&out.join(format!("glass-reference-type-{side}.png"))).unwrap();
        println!("{}", out.join(format!("*-{side}.png")).display());
    }
}

/// The window as it shows now, at 1x.
fn picture(t: &mut T, gpu: &mut Option<rf_vulkan::VulkanRenderer>) -> renderfi::Surface {
    let (w, h) = showcase::SIZE;
    match gpu {
        Some(g) => {
            let (list, fonts) = t.ui().prepare_frame(w, h);
            g.render_to_surface(list, fonts, w as u32, h as u32, 1.0, 0xFF00_0000).expect("Vulkan renders")
        }
        None => t.ui().render(w as u32, h as u32, 1.0),
    }
}

/// A part of a picture.
fn cut(s: &renderfi::Surface, (x, y, w, h): (u32, u32, u32, u32)) -> renderfi::Surface {
    let mut out = renderfi::Surface::new(w, h);
    let (pixels, stride) = out.pixels_mut();
    for yy in 0..h {
        for xx in 0..w {
            let (sx, sy) = (x + xx, y + yy);
            if sx < s.width() && sy < s.height() {
                pixels[(yy * stride + xx) as usize] = s.pixel(sx, sy) | 0xFF00_0000;
            }
        }
    }
    out
}

/// Pictures in rows of `per_row`, with a gap of 4 dark pixels.
fn sheet(shots: &[renderfi::Surface], per_row: usize) -> renderfi::Surface {
    let (w, h) = (shots[0].width(), shots[0].height());
    let rows = shots.len().div_ceil(per_row) as u32;
    let cols = per_row.min(shots.len()) as u32;
    let gap = 4;
    let mut out = renderfi::Surface::new(cols * (w + gap) - gap, rows * (h + gap) - gap);
    out.clear(0xFF20_2228);
    let (pixels, stride) = out.pixels_mut();
    for (i, s) in shots.iter().enumerate() {
        let (ox, oy) = ((i as u32 % cols) * (w + gap), (i as u32 / cols) * (h + gap));
        for y in 0..h {
            for x in 0..w {
                pixels[((oy + y) * stride + ox + x) as usize] = s.pixel(x, y) | 0xFF00_0000;
            }
        }
    }
    out
}
