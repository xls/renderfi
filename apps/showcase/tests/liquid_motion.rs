//! The tab bar of the Liquid Glass demo's phone in the real window loop
//! (`rf_app::turn` on the headless platform), with input as the backends
//! send it: a tap moves the lens to the tab and it stretches on the way, a
//! press and a drag along the bar (a mouse and a finger) lift it and move
//! it, and a scroll of the page down makes the bar small (a scroll-state
//! container query) and a scroll up brings it back.
//!
//! `pictures_of_the_moving_glass` (ignored, run by hand) draws strips of
//! frames to look at: out/liquid-motion-<what>.png, one frame of the phone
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
    /// The Liquid Glass demo with the Liquid Glass skin.
    fn open(scheme: Scheme) -> T {
        let mut platform = pf::Platform::headless();
        platform.set_virtual_clock(DISPLAY);
        let mut app = showcase::app::App::new();
        app.init(&mut platform).expect("a headless window");
        let mut t = T { platform, app };
        t.turns(10);
        let demo = showcase::demos::find("effects/liquid-glass").unwrap();
        let stage = &mut t.app.window().ui;
        stage.show.open(&mut stage.ui, demo);
        assert!(stage.show.set_skin(&mut stage.ui, "liquid-glass", scheme));
        // a low code panel: room for the whole phone on the stage
        let code = t.ui().find("code").unwrap();
        t.ui().set(code, "height", 60.0).unwrap();
        t.turns(40);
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
        self.ui().select(&format!("#stage .phone {selector}")).unwrap()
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

    fn active(&mut self) -> i64 {
        let tabs = self.one("tabs");
        match self.ui().get(tabs, "active") {
            Ok(renderfi::Value::Int(i)) => i,
            other => panic!("active: {other:?}"),
        }
    }

    fn mouse(&mut self, (x, y): (f32, f32), pressed: Option<bool>) {
        let window = self.window();
        self.send([pf::Event::PointerMoved { window, x, y }]);
        if let Some(pressed) = pressed {
            self.send([pf::Event::PointerButton { window, x, y, button: pf::MouseButton::Left, pressed, mods: NONE }]);
        }
    }

    fn finger(&mut self, (x, y): (f32, f32), phase: pf::PointerPhase) {
        let window = self.window();
        self.send([pf::Event::Pointer { window, x, y, phase, kind: pf::PointerKind::Touch, id: 1, button: pf::MouseButton::Left, mods: NONE }]);
    }

    fn wheel(&mut self, at: (f32, f32), dy: f32) {
        let window = self.window();
        self.mouse(at, None);
        self.send([pf::Event::Wheel { window, dx: 0.0, dy, mods: NONE, source: pf::WheelSource::Unknown }]);
    }

    fn has(&mut self, node: NodeId, class: &str) -> bool {
        self.ui().has_class(node, class)
    }
}

/// A tap on a tab: the page changes, and the lens goes there over several
/// frames, longer while it moves (its front edge leads), and settles on
/// the tab. A press and a drag along the bar lift the lens, it follows the
/// pointer, the tab under it is marked, and the release shows that tab. A
/// finger does the same. A scroll down makes the bar small, a scroll up
/// brings it back.
#[test]
fn the_tab_bar_of_the_phone_moves_like_ios() {
    let mut t = T::open(Scheme::Dark);
    let buttons = t.all("tab-button");
    assert_eq!(buttons.len(), 4, "Feed, Saved, News, Send");
    let phone = *t.ui().select("#stage .phone").unwrap().first().unwrap();
    let (r, hit) = (t.ui().screen_rect(phone).unwrap(), t.middle(buttons[3]));
    assert!(r.y + r.height <= 820.0 - 60.0 && t.ui().hit_test(hit.0, hit.1).is_some_and(|n| t.app.window().ui.ui.context().node(n).is_some_and(|x| x.parent.is_some())), "the phone is on the stage: {r:?} in {:?}, position {:?}", t.ui().select("#stage .e-liquid").unwrap().first().and_then(|&n| t.app.window().ui.ui.layout(n).map(|l| l.content)), t.ui().computed_text(phone, "position"));
    let strip = t.one("tab-strip");
    let (sx, sw) = t.span(strip);
    assert!((sx + sw / 2.0 - (r.x + r.width / 2.0)).abs() < 1.0 && sw < r.width, "the bar is in the middle of the phone: {sx} {sw} {r:?}");
    let ind = t.one("tab-indicator");
    assert_eq!(t.active(), 0);
    let rest = t.span(ind);
    assert!((rest.0 - t.span(buttons[0]).0).abs() < 0.5, "the lens is on Feed");
    // a tap on Saved
    let at = t.middle(buttons[1]);
    t.mouse(at, Some(true));
    t.turns(1);
    assert!(t.has(ind, "lifted"), "a press lifts the lens");
    t.mouse(at, Some(false));
    let mut widths = Vec::new();
    for _ in 0..40 {
        t.turns(1);
        widths.push(t.span(ind).1);
    }
    assert_eq!(t.active(), 1);
    assert!(!t.has(ind, "lifted"));
    assert!(t.ui().select("#stage .phone .cards").unwrap().iter().any(|&n| t.app.window().ui.ui.is_displayed(n)), "the Saved page shows");
    let most = widths.iter().copied().fold(0.0, f32::max);
    assert!(most > rest.1 + 6.0, "it stretches on the way: {widths:?}");
    let to = t.span(buttons[1]);
    let now = t.span(ind);
    assert!((now.0 - to.0).abs() < 0.5 && (now.1 - to.1).abs() < 0.5, "it settles on Saved: {now:?} {to:?}");
    // press on Saved and drag to Send with the mouse
    let (from, to) = (t.middle(buttons[1]), t.middle(buttons[3]));
    t.mouse(from, Some(true));
    t.turns(1);
    for k in 1..=8 {
        let x = from.0 + (to.0 - from.0) * k as f32 / 8.0;
        t.mouse((x, from.1), None);
        t.turns(1);
        if k == 4 {
            // (the edges follow in 60ms)
            t.turns(6);
            assert!(t.has(ind, "dragging") && t.has(ind, "lifted"), "the lens is held");
            assert!(t.has(buttons[2], "lensed"), "News is under the lens half way");
            let (x0, w) = t.span(ind);
            assert!((x0 + w / 2.0 - x).abs() < 3.0, "the lens follows the pointer: {x0} {w} {x}");
        }
    }
    t.mouse(to, Some(false));
    t.turns(40);
    assert_eq!(t.active(), 3, "the release shows Send");
    assert!(!t.has(ind, "lifted") && !t.has(ind, "dragging"));
    // a finger back to Feed
    let (from, to) = (t.middle(buttons[3]), t.middle(buttons[0]));
    t.finger(from, pf::PointerPhase::Down);
    t.turns(1);
    for k in 1..=8 {
        t.finger((from.0 + (to.0 - from.0) * k as f32 / 8.0, from.1), pf::PointerPhase::Moved);
        t.turns(1);
    }
    t.finger(to, pf::PointerPhase::Up);
    t.turns(40);
    assert_eq!(t.active(), 0, "a finger drags the lens too");
    // scroll the page down: the bar gets small; up: it is whole again
    let strip = t.one("tab-strip");
    let whole = t.span(strip).1;
    let screen = t.one(".screen");
    let over = t.middle(screen);
    t.wheel(over, 120.0);
    t.turns(40);
    let small = t.span(strip).1;
    let (y0, y1) = (t.ui().screen_rect(strip).unwrap(), t.ui().screen_rect(screen).unwrap());
    assert!((y1.y + y1.height) - (y0.y + y0.height / 2.0) < 60.0, "the bar stays at the bottom of the screen: {y0:?} in {y1:?}");
    assert!(small < whole * 0.6, "the bar folds while the page scrolls down: {whole} to {small}");
    t.wheel(over, -60.0);
    t.turns(40);
    let back = t.span(strip).1;
    assert!((back - whole).abs() < 1.0, "a scroll up brings it back: {back} of {whole}");
}

/// Strips of frames of the phone to look at (see the top of the file).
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
        let mut t = T::open(scheme);
        let frame = *t.ui().select("#stage .phone").unwrap().first().unwrap();
        let r = t.ui().screen_rect(frame).unwrap();
        // the lower part of the phone: the bar and the page above it
        let crop = (r.x as u32, (r.y + r.height - 250.0).max(0.0) as u32, r.width as u32, 250u32);
        let whole = (r.x as u32, r.y as u32, r.width as u32, r.height as u32);
        let buttons = t.all("tab-button");
        let mut shots: Vec<renderfi::Surface> = Vec::new();
        let mut shoot = |t: &mut T, shots: &mut Vec<renderfi::Surface>, c: (u32, u32, u32, u32)| shots.push(cut(&picture(t, &mut gpu), c));
        // a tap on News: 14 frames
        let at = t.middle(buttons[2]);
        t.mouse(at, Some(true));
        t.turns(1);
        shoot(&mut t, &mut shots, crop);
        t.mouse(at, Some(false));
        for _ in 0..13 {
            t.turns(1);
            shoot(&mut t, &mut shots, crop);
        }
        sheet(&shots, 7).save(&out.join(format!("liquid-motion-tap-{side}.png"))).unwrap();
        t.turns(40);
        // a press on News, a drag to Feed, a release: 16 frames
        shots.clear();
        let (from, to) = (t.middle(buttons[2]), t.middle(buttons[0]));
        t.mouse(from, Some(true));
        t.turns(2);
        shoot(&mut t, &mut shots, crop);
        for k in 1..=8 {
            t.mouse((from.0 + (to.0 - from.0) * k as f32 / 8.0, from.1), None);
            t.turns(1);
            shoot(&mut t, &mut shots, crop);
        }
        t.mouse(to, Some(false));
        for _ in 0..7 {
            t.turns(1);
            shoot(&mut t, &mut shots, crop);
        }
        sheet(&shots, 8).save(&out.join(format!("liquid-motion-drag-{side}.png"))).unwrap();
        t.turns(40);
        // the page scrolls down, then up: the whole phone, 12 frames
        shots.clear();
        let screen = t.one(".screen");
        let over = t.middle(screen);
        shoot(&mut t, &mut shots, whole);
        t.wheel(over, 120.0);
        for k in 0..6 {
            t.turns(if k == 0 { 1 } else { 3 });
            shoot(&mut t, &mut shots, whole);
        }
        t.wheel(over, -60.0);
        for k in 0..5 {
            t.turns(if k == 0 { 1 } else { 3 });
            shoot(&mut t, &mut shots, whole);
        }
        sheet(&shots, 6).save(&out.join(format!("liquid-motion-scroll-{side}.png"))).unwrap();
        println!("{}", out.join(format!("liquid-motion-*-{side}.png")).display());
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
