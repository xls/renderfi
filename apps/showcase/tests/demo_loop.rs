//! Demos of the showcase in its real window loop (`rf_app::turn` on the
//! headless platform), with input as the backends send it: the scroll-to
//! buttons, the font weight animation, the counters and the container
//! query splitter. Pictures go to
//! out/demo-loop-*.png.
use renderfi::NodeId;
use rf_app::{App as _, Flow};
use rf_platform as pf;
use rf_widgets::skin::Scheme;
use std::time::Duration;
use renderfi::time::Instant;

const DISPLAY: Duration = Duration::from_micros(16667);
const NONE: pf::Modifiers = pf::Modifiers { shift: false, ctrl: false, alt: false, logo: false };

struct T {
    platform: pf::Platform,
    app: showcase::app::App,
}

impl T {
    fn open(demo: &str) -> T {
        let mut platform = pf::Platform::headless();
        platform.set_virtual_clock(DISPLAY);
        let mut app = showcase::app::App::new();
        app.init(&mut platform).expect("a headless window");
        let mut t = T { platform, app };
        t.turns(10);
        let demo = showcase::demos::find(demo).unwrap();
        let stage = &mut t.app.window().ui;
        stage.show.open(&mut stage.ui, demo);
        t.turns(30);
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

    fn click(&mut self, node: NodeId) {
        let r = self.ui().screen_rect(node).unwrap();
        let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
        let window = self.window();
        let press = |pressed| pf::Event::PointerButton { window, x, y, button: pf::MouseButton::Left, pressed, mods: NONE };
        self.send([pf::Event::PointerMoved { window, x, y }, press(true), press(false)]);
        self.turns(2);
    }

    fn skin(&mut self, name: &str, scheme: Scheme) {
        let stage = &mut self.app.window().ui;
        assert!(stage.show.set_skin(&mut stage.ui, name, scheme), "no skin {name}");
        self.turns(3);
    }

    /// The node of the demo on the stage with this class.
    fn node(&mut self, selector: &str) -> NodeId {
        let all = self.ui().select(&format!("#stage {selector}")).unwrap();
        *all.first().unwrap_or_else(|| panic!("no {selector}"))
    }

    fn save(&mut self, name: &str) -> renderfi::Surface {
        std::fs::create_dir_all("../../out").ok();
        let s = self.ui().render(1280, 720, 1.0);
        let _ = s.save(std::path::Path::new(&format!("../../out/demo-loop-{name}.png")));
        s
    }
}

fn color(v: Option<renderfi::Value>) -> u32 {
    match v {
        Some(renderfi::Value::Color(c)) => c,
        other => panic!("not a colour: {other:?}"),
    }
}

/// Relative luminance difference of two 0xAARRGGBB colours, 0 to 1.
fn contrast(a: u32, b: u32) -> f32 {
    let l = |c: u32| (0..3).map(|i| ((c >> (i * 8)) & 0xFF) as f32 / 255.0 * [0.07, 0.72, 0.21][i]).sum::<f32>();
    (l(a) - l(b)).abs()
}

/// The ink (sum of the green channel, in thousands) of `r` in `s`.
fn ink(s: &renderfi::Surface, r: renderfi::Rect) -> f64 {
    let (x0, x1) = (r.x.max(0.0) as u32, (r.x + r.width).min(s.width() as f32 - 1.0) as u32);
    (r.y as u32..(r.y + r.height) as u32).flat_map(|y| (x0..x1).map(move |x| (x, y))).map(|(x, y)| ((s.pixel(x, y) >> 8) & 0xFF) as f64).sum::<f64>() / 1000.0
}

/// The fonts demo: the weight goes from 100 to 900 in small steps, the
/// same on the CPU renderer and on Vulkan (when the machine has a device):
/// the ink of the text grows in every frame or stays, and never jumps.
#[test]
fn the_font_weight_animation_is_smooth_on_cpu_and_vulkan() {
    let mut t = T::open("text/fonts");
    let mut gpu = rf_vulkan::VulkanRenderer::new(&rf_vulkan::VulkanOptions::default()).map_err(|e| eprintln!("SKIPPED Vulkan: no device ({e})")).ok();
    // (from the start of a pass: the animation alternates every 2.4 s)
    let vary = t.node(".vary");
    t.ui().replay_animations(Some(vary));
    let mut cpu_inks = Vec::new();
    for _ in 0..140 {
        t.turns(1);
        let r = t.ui().screen_rect(vary).unwrap();
        let (list, fonts) = t.ui().prepare_frame(1280.0, 720.0);
        let mut whole = renderfi::Surface::new(1280, 720);
        rf_render::FatmapRenderer::new(0).render(list, fonts, &mut whole, 1.0, 0xFF00_0000);
        let cpu = ink(&whole, r);
        if let Some(gpu) = gpu.as_mut() {
            let v = gpu.render_to_surface(list, fonts, 1280, 720, 1.0, 0xFF00_0000).expect("Vulkan renders");
            let g = ink(&v, r);
            assert!((g - cpu).abs() < cpu * 0.02, "Vulkan {g} and CPU {cpu} draw the same weight");
        }
        cpu_inks.push(cpu);
    }
    t.save("fonts-heavy");
    let (first, top) = (cpu_inks[0], cpu_inks.iter().copied().fold(0.0, f64::max));
    assert!(top > first * 1.5, "the text gets much heavier: {first} to {top}");
    let rise: Vec<f64> = cpu_inks.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(rise.iter().all(|d| *d >= -0.5), "the weight only grows in the first pass: {cpu_inks:?}");
    let biggest = rise.iter().copied().fold(0.0, f64::max);
    assert!(biggest < (top - first) / 10.0, "a jump of {biggest}: {cpu_inks:?}");
}

/// The scroll-to demo: the button scrolls to row 30, and row 30 shows
/// highlighted (the accent background and its readable text colour). The
/// rows 30 and 60 are even rows: the rule of the even rows was more
/// specific than the rule of the target rows, so they had the dark text
/// of the highlight on the plain background.
#[test]
fn the_scroll_to_target_row_is_highlighted_in_every_skin() {
    let mut t = T::open("scrolling/scroll-to");
    // a low code panel: the skins with large text put the list under it
    let code = t.ui().find("code").unwrap();
    t.ui().set(code, "height", 100.0).unwrap();
    for reduced in [false, true] {
        if reduced {
            let switch = t.ui().find("reduced").unwrap();
            t.click(switch);
            assert!(t.ui().reduced_motion());
        }
        for (skin, scheme) in [("default", Scheme::Dark), ("default", Scheme::Light), ("harbor", Scheme::Dark), ("mono", Scheme::Light), ("slate", Scheme::Dark), ("platform", Scheme::Dark)] {
            t.skin(skin, scheme);
            // (to the top first: the "Row 1" button)
            let top = t.node(".row button");
            t.click(top);
            t.turns(90);
            let button = t.node(".row button.try");
            t.click(button);
            t.turns(90);
            let (r1, r30, r60) = (t.node(".row-item.r1"), t.node(".row-item.r30"), t.node(".row-item.r60"));
            let r29 = t.node(".row-item.r29");
            let accent = color(t.ui().computed(r1, "background-color"));
            for row in [r30, r60] {
                assert_eq!(color(t.ui().computed(row, "background-color")), accent, "{skin}: the target row has the accent background");
            }
            let label = t.ui().context().node(r30).unwrap().children[0];
            let ink = color(t.ui().computed(label, "color"));
            assert!(contrast(ink, accent) > 0.3, "{skin}: the text of row 30 is readable on the accent ({ink:08x} on {accent:08x})");
            // the picture: row 30 is in the list's view, drawn in the accent
            let list = t.node(".list");
            let (lr, rr) = (t.ui().screen_rect(list).unwrap(), t.ui().screen_rect(r30).unwrap());
            assert!(rr.y >= lr.y - 0.5 && rr.y + rr.height <= lr.y + lr.height + 0.5, "{skin}: row 30 is in view: {rr:?} in {lr:?}");
            let s = t.save(&format!("scroll-to-{skin}-{}", if reduced { "reduced" } else { "motion" }));
            let px = s.pixel((rr.x + rr.width - 8.0) as u32, (rr.y + rr.height / 2.0) as u32);
            let other = s.pixel((rr.x + rr.width - 8.0) as u32, (t.ui().screen_rect(r29).unwrap().y + rr.height / 2.0) as u32);
            assert!(contrast(px, accent) < 0.02, "{skin}: row 30 is drawn in the accent: {px:08x}, not {accent:08x}");
            assert!(contrast(px, other) > 0.05, "{skin}: row 30 stands out from row 29: {px:08x} and {other:08x}");
        }
    }
}

/// The counters demo, as a browser draws the same tree: a vertical outline
/// 1, 2, 2.1, 2.2, 3, 3.1, 3.2 with the number before the text, and steps
/// with a round marker that holds its numeral.
#[test]
fn the_counters_demo_is_an_outline() {
    let mut t = T::open("modern/counters");
    t.save("counters");
    let entries = t.ui().select("#stage .entry").unwrap();
    let mut shown = Vec::new();
    let mut last_y = f32::MIN;
    for e in entries {
        let r = t.ui().screen_rect(e).unwrap();
        if r.height == 0.0 {
            continue; // display: none
        }
        let node = t.ui().context().node(e).unwrap().children.clone();
        let marker = node.iter().copied().find(|&c| t.ui().is_generated(c)).expect("a ::before");
        let text = t.ui().get(e, "text").unwrap().as_str().unwrap().to_string();
        let number = t.ui().get(marker, "text").unwrap().as_str().unwrap().trim().to_string();
        // one entry per line, below the one before, on one line
        assert!(r.y >= last_y + 10.0, "{text} is below the entry before it");
        assert!(r.height < 24.0, "{text} is on one line: {r:?}");
        let m = t.ui().screen_rect(marker).unwrap();
        assert!(m.x <= r.x + 0.5 && m.x + m.width < r.x + r.width, "the number of {text} stands before it");
        last_y = r.y;
        shown.push(format!("{number} {text}"));
    }
    assert_eq!(shown, ["1 Getting started", "2 Markup", "2.1 Elements", "2.2 Attributes", "3 CSS", "3.1 Selectors", "3.2 The cascade"]);
    // the steps: I, II, III in a circle of 28 pixels, on the line of their text
    let steps = t.ui().select("#stage .step").unwrap();
    let mut numerals = Vec::new();
    for s in steps {
        let r = t.ui().screen_rect(s).unwrap();
        let marker = t.ui().context().node(s).unwrap().children[0];
        let m = t.ui().screen_rect(marker).unwrap();
        assert!((m.width, m.height) == (28.0, 28.0), "{m:?}");
        assert!(r.height <= 30.0 && m.y >= r.y - 0.5 && m.y + m.height <= r.y + r.height + 0.5, "the marker sits in its line: {m:?} in {r:?}");
        numerals.push(t.ui().get(marker, "text").unwrap().as_str().unwrap().to_string());
    }
    assert_eq!(numerals, ["I", "II", "III"]);
    assert!(t.ui().take_warnings().is_empty());
}

/// The container query demo: dragging the splitter changes the width of
/// the area in the same frame, although the area has a `transition` on
/// its width (for the button). The drag once ran that transition: the
/// width followed the pointer 1.5 s late.
#[test]
fn the_container_splitter_follows_the_pointer_at_once() {
    let mut t = T::open("modern/container");
    let (area, handle) = (t.node(".area"), t.node(".handle"));
    let start = t.ui().screen_rect(area).unwrap().width;
    let h = t.ui().screen_rect(handle).unwrap();
    let (x, y) = (h.x + h.width / 2.0, h.y + h.height / 2.0);
    let window = t.window();
    t.send([pf::Event::PointerMoved { window, x, y }, pf::Event::PointerButton { window, x, y, button: pf::MouseButton::Left, pressed: true, mods: NONE }]);
    t.turns(1);
    let mut slowest = Duration::ZERO;
    for step in 1..=30 {
        let to = x - step as f32 * 10.0;
        t.send([pf::Event::PointerMoved { window, x: to, y }]);
        let at = Instant::now();
        t.turns(1);
        slowest = slowest.max(at.elapsed());
        let w = t.ui().screen_rect(area).unwrap().width;
        let want = (start - step as f32 * 10.0).max(160.0);
        assert!((w - want).abs() <= 1.0, "step {step}: the area is {w} wide in the frame of the move, not {want}");
    }
    t.send([pf::Event::PointerButton { window, x: x - 300.0, y, button: pf::MouseButton::Left, pressed: false, mods: NONE }]);
    t.turns(2);
    t.save("container-dragged");
    // the narrow layout of the cards: the art above the text
    let (art, text) = (t.node(".art"), t.node(".card .text"));
    assert!(t.ui().screen_rect(text).unwrap().y > t.ui().screen_rect(art).unwrap().y, "below 300 pixels the card is a column");
    eprintln!("container drag: slowest turn {:.2} ms", slowest.as_secs_f64() * 1e3);
}

/// Scroll every scroll container above `node` to `y` (as far as it can).
fn scroll_above(t: &mut T, node: NodeId, y: f32) {
    let mut at = t.ui().context().node(node).unwrap().parent;
    while let Some(n) = at.filter(|n| !n.is_null()) {
        t.ui().set_scroll_offset(n, 0.0, y);
        at = t.ui().context().node(n).unwrap().parent;
    }
    t.turns(3);
}

/// Enter and exit: the popup opens under its button and never covers it,
/// at several window sizes and scales, scrolled or not, in every skin.
/// The button stays the node under the pointer, and a second click on it
/// closes the popup. Pictures: out/demo-loop-popup-*.png.
#[test]
fn the_popup_opens_under_its_button_and_the_button_closes_it() {
    let mut t = T::open("transitions/enter-exit");
    let window = t.window();
    let mut tried = 0;
    for (skin, scheme) in [("default", Scheme::Dark), ("default", Scheme::Light), ("harbor", Scheme::Dark), ("mono", Scheme::Light), ("slate", Scheme::Dark), ("tokyo", Scheme::Dark), ("platform", Scheme::Light)] {
        t.skin(skin, scheme);
        for (w, h, scale) in [(1280.0, 820.0, 1.0), (900.0, 560.0, 1.25), (1600.0, 1000.0, 2.0), (640.0, 420.0, 1.5), (1000.0, 300.0, 1.0)] {
            t.send([pf::Event::Resized { window, width: w as u32, height: h as u32, scale }]);
            t.turns(5);
            for scrolled in [false, true] {
                let what = format!("{skin} {} {w}x{h} at {scale}{}", scheme.class(), if scrolled { ", scrolled" } else { "" });
                let (button, popup) = (t.node(".pop-switch"), t.node(".popup"));
                if scrolled {
                    // every scroll container above the button scrolls a little
                    // (as far as it can)
                    scroll_above(&mut t, button, 30.0);
                }
                let b = t.ui().screen_rect(button).unwrap();
                let (cx, cy) = (b.x + b.width / 2.0, b.y + b.height / 2.0);
                // (in a small window the code panel can cover the demo: then
                // there is no button to press)
                if !t.ui().hit_test(cx, cy).is_some_and(|h| t.ui().context().tree().is_ancestor(button, h)) {
                    eprintln!("{what}: the button is covered, not tried");
                    if scrolled {
                        scroll_above(&mut t, button, 0.0);
                    }
                    continue;
                }
                tried += 1;
                t.click(button);
                t.turns(30);
                let p = t.ui().screen_rect(popup).unwrap();
                assert!(p.height > 20.0, "{what}: the popup shows: {p:?}");
                let overlap = p.x < b.x + b.width && b.x < p.x + p.width && p.y < b.y + b.height && b.y < p.y + p.height;
                assert!(!overlap, "{what}: the popup {p:?} covers its button {b:?}");
                let hit = t.ui().hit_test(cx, cy);
                assert!(hit.is_some_and(|h| t.ui().context().tree().is_ancestor(button, h)), "{what}: the pointer on the button finds {hit:?}, not the button");
                if scale == 1.0 && !scrolled {
                    t.save(&format!("popup-{skin}-{}", scheme.class()));
                }
                t.click(button);
                t.turns(30);
                assert_eq!(t.ui().screen_rect(popup).map(|r| r.height).unwrap_or(0.0), 0.0, "{what}: the second click closes the popup");
                if scrolled {
                    scroll_above(&mut t, button, 0.0);
                }
            }
        }
    }
    assert!(tried >= 50, "only {tried} cases had a button to press");
}

/// The glyphs of a display list (nested lists too) on the line `y0..y1`:
/// (font id, glyph id, x, size).
fn glyphs_in(list: &renderfi::DisplayList, offset: (f32, f32), y0: f32, y1: f32, out: &mut Vec<(u32, u16, f32, f32)>) {
    for c in &list.cmds {
        match c {
            renderfi::Cmd::Glyphs { origin, glyphs, .. } => {
                for g in glyphs {
                    let (x, y) = (offset.0 + origin.0 + g.x, offset.1 + origin.1 + g.y);
                    if (y0..y1).contains(&y) {
                        out.push((g.font.0, g.glyph.0, x, g.size));
                    }
                }
            }
            renderfi::Cmd::List { list, offset: o } => glyphs_in(list, (offset.0 + o.0, offset.1 + o.1), y0, y1, out),
            _ => {}
        }
    }
}

/// The fonts demo in a window with a scale (1, 1.25 and 2), with the
/// fonts of the system, drawn on Vulkan. In every frame of a pass from
/// 100 to 900 the text has the same glyphs at the same size, each glyph is
/// right of where it was or stays (the advances only grow), the ink grows
/// steadily, and a weight between two faces blends from one of them
/// towards the other without passing it. With Noto Sans installed (Thin,
/// Light, Medium, Black) next to the bundled regular and bold faces, a
/// weight such as 250 was the regular face drawn 150 lighter: its blend
/// stopped at Light, so the text jumped to Light and back. A strip of
/// frames goes to out/demo-loop-weight-strip-*.png.
#[test]
fn the_font_weight_grows_steadily_at_every_scale_on_vulkan() {
    for scale in [1.0f32, 1.25, 2.0] {
        // (a renderer for each window: its glyphs are those of one font collection)
        let Ok(mut gpu) = rf_vulkan::VulkanRenderer::new(&rf_vulkan::VulkanOptions::default()) else {
            eprintln!("SKIPPED: no Vulkan device");
            return;
        };
        let mut t = T::open("text/fonts");
        let window = t.window();
        let (w, h) = (1280.0f32, 720.0f32);
        let (pw, ph) = ((w * scale) as u32, (h * scale) as u32);
        t.send([pf::Event::Resized { window, width: w as u32, height: h as u32, scale }]);
        t.turns(5);
        let vary = t.node(".vary");
        t.ui().replay_animations(Some(vary));
        let mut inks = Vec::new();
        let mut runs = Vec::new();
        let mut strip = renderfi::Surface::new(1, 1);
        let mut first_rect = None;
        for frame in 0..140 {
            t.turns(1);
            let r = t.ui().screen_rect(vary).unwrap();
            let fr = *first_rect.get_or_insert(r);
            assert!((r.height - fr.height).abs() < 0.5 && (r.y - fr.y).abs() < 0.5, "scale {scale}, frame {frame}: the text box moves: {r:?}, first {fr:?}");
            let (list, fonts) = t.ui().prepare_frame(w, h);
            let mut gl = Vec::new();
            glyphs_in(list, (0.0, 0.0), r.y, r.y + r.height, &mut gl);
            // (the glyphs of the text itself, not of a label next to it)
            let big = gl.iter().map(|g| g.3).fold(0.0, f32::max);
            assert!(big > 0.0, "scale {scale}, frame {frame}: no glyphs on the line of the text {r:?}");
            gl.retain(|g| g.3 == big);
            // each face drawn at another weight blends towards the next
            // face and does not pass it (it starts from one of the two
            // faces around the weight)
            for g in &gl {
                let id = renderfi::FontId(g.0);
                if let Some((partner, _)) = fonts.weight_partner(id) {
                    let (own, other) = (fonts.traits(renderfi::FontId(id.face().0)).weight as i32, fonts.traits(partner).weight as i32);
                    assert!(id.synth_weight().abs() <= (other - own).abs(), "scale {scale}, frame {frame}: the face of {own} drawn {} heavier blends past the face of {other}", id.synth_weight());
                }
            }
            let v = gpu.render_to_surface(list, fonts, pw, ph, scale, 0xFF00_0000).expect("Vulkan renders");
            let dev = renderfi::Rect::new(r.x * scale, r.y * scale, r.width * scale, r.height * scale);
            inks.push(ink(&v, dev));
            runs.push(gl);
            if frame % 10 == 0 {
                // (every tenth frame, one under the other)
                let (sw, sh) = (dev.width as u32, dev.height as u32 + 2);
                let mut next = renderfi::Surface::new(sw, sh * (frame / 10 + 1));
                let (old, ow) = strip.pixels();
                let old: Vec<u32> = old.to_vec();
                let oh = if ow > 1 { old.len() as u32 / ow } else { 0 };
                let (px, nw) = next.pixels_mut();
                for y in 0..oh.min(sh * (frame / 10)) {
                    for x in 0..ow.min(nw) {
                        px[(y * nw + x) as usize] = old[(y * ow + x) as usize];
                    }
                }
                for y in 0..sh - 2 {
                    for x in 0..sw {
                        px[((sh * (frame / 10) + y) * nw + x) as usize] = v.pixel((dev.x as u32 + x).min(pw - 1), (dev.y as u32 + y).min(ph - 1));
                    }
                }
                strip = next;
            }
        }
        std::fs::create_dir_all("../../out").ok();
        let _ = strip.save(std::path::Path::new(&format!("../../out/demo-loop-weight-strip-{scale}.png")));
        // the same glyphs in every frame, in the same fonts or in fonts
        // that only grow in weight
        let ids = |g: &Vec<(u32, u16, f32, f32)>| g.iter().map(|x| x.1).collect::<Vec<_>>();
        for (i, g) in runs.iter().enumerate() {
            assert_eq!(ids(g), ids(&runs[0]), "scale {scale}, frame {i}: other glyphs");
            assert!(g.iter().all(|x| x.3 == runs[0][0].3), "scale {scale}, frame {i}: another size: {g:?}");
        }
        let fonts: Vec<Vec<u32>> = runs.iter().map(|g| g.iter().map(|x| x.0).collect()).collect();
        let xs: Vec<f32> = runs.iter().map(|g| g.last().map_or(0.0, |x| x.2)).collect();
        eprintln!("scale {scale}: last glyph x {xs:?}\nfonts {:?}\ninks {inks:?}", fonts.iter().map(|f| format!("{:x}", f[0])).collect::<Vec<_>>());
        let top = inks.iter().copied().fold(0.0, f64::max);
        let rise: Vec<f64> = inks.windows(2).map(|w| w[1] - w[0]).collect();
        let biggest = rise.iter().copied().fold(0.0, f64::max);
        assert!(top > inks[0] * 1.5, "scale {scale}: the text gets much heavier: {inks:?}");
        assert!(rise.iter().all(|d| *d >= -0.01 * top), "scale {scale}: the ink only grows in the first pass: {inks:?}");
        assert!(biggest < (top - inks[0]) / 10.0, "scale {scale}: a jump of {biggest}: {inks:?}");
        let moves: Vec<f32> = xs.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(moves.iter().all(|d| *d >= -0.01), "scale {scale}: the last glyph moves back: {xs:?}");
        let span = xs[xs.len() - 1] - xs[0];
        assert!(moves.iter().all(|d| *d <= span.abs() / 10.0 + 0.5), "scale {scale}: the last glyph jumps: {xs:?}");
    }
}

/// Glass: the round play button in the frosted pane, drawn on Vulkan at
/// several scales, also under the pointer. Its rim has no light fringe:
/// along each ray from its middle, a pixel on the edge is not lighter
/// than the button and the glass on both sides of it. (The white
/// background color of the button showed through the soft edge of its
/// gradient.) Vulkan and the CPU draw the same. Pictures, eight times
/// larger: out/glass-play-*.png.
#[test]
fn the_glass_play_button_has_a_clean_round_edge() {
    let Ok(mut gpu) = rf_vulkan::VulkanRenderer::new(&rf_vulkan::VulkanOptions::default()) else {
        eprintln!("SKIPPED: no Vulkan device");
        return;
    };
    let light = |p: u32| ((p >> 16) & 0xFF) + ((p >> 8) & 0xFF) + (p & 0xFF);
    for scale in [1.0f32, 1.25, 1.5, 2.0] {
        for hover in [false, true] {
            let what = format!("scale {scale}{}", if hover { ", under the pointer" } else { "" });
            let mut t = T::open("effects/glass");
            let window = t.window();
            let (w, h) = (1280.0f32, 720.0f32);
            let (pw, ph) = ((w * scale) as u32, (h * scale) as u32);
            t.send([pf::Event::Resized { window, width: w as u32, height: h as u32, scale }]);
            t.turns(5);
            let play = t.node(".play");
            if hover {
                let r = t.ui().screen_rect(play).unwrap();
                t.send([pf::Event::PointerMoved { window, x: r.x + r.width / 2.0, y: r.y + r.height / 2.0 }]);
                t.turns(20);
            }
            let r = t.ui().screen_rect(play).unwrap();
            let (list, fonts) = t.ui().prepare_frame(w, h);
            let v = gpu.render_to_surface(list, fonts, pw, ph, scale, 0xFF00_0000).expect("Vulkan renders");
            let mut cpu = renderfi::Surface::new(pw, ph);
            rf_render::FatmapRenderer::new(0).render(list, fonts, &mut cpu, scale, 0xFF00_0000);
            let (cx, cy, radius) = ((r.x + r.width / 2.0) * scale, (r.y + r.height / 2.0) * scale, r.width / 2.0 * scale);
            for (name, pic) in [("Vulkan", &v), ("CPU", &cpu)] {
                for k in 0..72 {
                    let a = k as f32 * std::f32::consts::TAU / 72.0;
                    let at = |d: f32| pic.pixel((cx + a.cos() * d) as u32, (cy + a.sin() * d) as u32);
                    let most = light(at(radius - 3.0)).max(light(at(radius + 3.0)));
                    for d in [radius - 1.0, radius - 0.5, radius, radius + 0.5, radius + 1.0] {
                        let p = at(d);
                        assert!(light(p) <= most + 24, "{what}, {name}: a light pixel {p:08x} on the rim at {} degrees (around it {most})", k * 5);
                    }
                }
            }
            // the same edge on both
            let (x0, y0, x1, y1) = ((cx - radius - 4.0) as u32, (cy - radius - 4.0) as u32, (cx + radius + 4.0) as u32, (cy + radius + 4.0) as u32);
            let mut worst = 0;
            for y in y0..y1 {
                for x in x0..x1 {
                    let (a, b) = (v.pixel(x, y), cpu.pixel(x, y));
                    worst = worst.max((0..3).map(|k| ((a >> (k * 8)) & 0xFF).abs_diff((b >> (k * 8)) & 0xFF)).max().unwrap());
                }
            }
            assert!(worst <= 40, "{what}: Vulkan and the CPU differ by {worst} at the button");
            if !hover {
                // 8 times larger, for the eye
                let (cw, ch) = (x1 - x0, y1 - y0);
                for (name, src) in [("vulkan", &v), ("cpu", &cpu)] {
                    let mut big = renderfi::Surface::new(cw * 8, ch * 8);
                    let (px, nw) = big.pixels_mut();
                    for y in 0..ch * 8 {
                        for x in 0..cw * 8 {
                            px[(y * nw + x) as usize] = src.pixel(x0 + x / 8, y0 + y / 8);
                        }
                    }
                    std::fs::create_dir_all("../../out").ok();
                    let _ = big.save(std::path::Path::new(&format!("../../out/glass-play-{name}-{scale}.png")));
                }
            }
        }
    }
}

/// Press on `node`'s middle, move by `dx` in `steps` turns (one move a
/// turn) and let go. `each` runs after every move.
fn swipe(t: &mut T, node: NodeId, dx: f32, steps: usize, mut each: impl FnMut(&mut T, usize)) {
    let r = t.ui().screen_rect(node).unwrap();
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    let window = t.window();
    t.send([pf::Event::PointerMoved { window, x, y }, pf::Event::PointerButton { window, x, y, button: pf::MouseButton::Left, pressed: true, mods: NONE }]);
    t.turns(1);
    for i in 1..=steps {
        t.send([pf::Event::PointerMoved { window, x: x + dx * i as f32 / steps as f32, y }]);
        t.turns(1);
        each(t, i);
    }
    t.send([pf::Event::PointerButton { window, x: x + dx, y, button: pf::MouseButton::Left, pressed: false, mods: NONE }]);
}

/// The pixels of `r` (x0, y0, x1, y1) that differ by more than
/// `tolerance` in a channel.
fn differ(a: &renderfi::Surface, b: &renderfi::Surface, r: (u32, u32, u32, u32), tolerance: u32) -> usize {
    let (x0, y0, x1, y1) = r;
    let channel = |c: u32, k: u32| (c >> (k * 8)) & 0xFF;
    (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).filter(|&(x, y)| (0..4).any(|k| channel(a.pixel(x, y), k).abs_diff(channel(b.pixel(x, y), k)) > tolerance)).count()
}

/// The swipe demo in the real loop, as a user reported it: a card thrown
/// to the right went on at full opacity under the list and showed again
/// at the right of the list. Now it fades with the distance on the whole
/// way, draws above the list, never reaches past the list, and goes; the
/// next card moves up. In every frame the CPU picture made from the
/// changes equals the full one, and Vulkan (when there is a device)
/// draws the same.
#[test]
fn a_thrown_card_fades_out_over_the_list_and_the_next_moves_up() {
    let mut t = T::open("input/swipe");
    let mut gpu = rf_vulkan::VulkanRenderer::new(&rf_vulkan::VulkanOptions::default()).map_err(|e| eprintln!("SKIPPED Vulkan: no device ({e})")).ok();
    let cards = t.ui().select("#stage .card").unwrap();
    let (top, next) = (cards[2], cards[1]);
    let card = t.ui().screen_rect(top).unwrap();
    // where the top card is drawn at rest (the y of its node-to-screen matrix)
    let home = t.ui().node_to_screen(top).unwrap()[5];
    let list_node = t.node(".list");
    let list = t.ui().screen_rect(list_node).unwrap();
    let width = card.width;
    let mut kept = rf_render::FatmapRenderer::new(0);
    let mut kept_surface = renderfi::Surface::new(1280, 720);
    let mut frame = move |t: &mut T| {
        let (dl, fonts) = t.ui().prepare_frame(1280.0, 720.0);
        let mut whole = renderfi::Surface::new(1280, 720);
        rf_render::FatmapRenderer::new(0).render(dl, fonts, &mut whole, 1.0, 0xFF00_0000);
        kept.render_changes(dl, fonts, &mut kept_surface, 1.0, 0xFF00_0000);
        assert_eq!(differ(&whole, &kept_surface, (0, 0, 1280, 720), 0), 0, "the picture from the changes equals the full one");
        if let Some(gpu) = gpu.as_mut() {
            let v = gpu.render_to_surface(dl, fonts, 1280, 720, 1.0, 0xFF00_0000).expect("Vulkan renders");
            assert!(differ(&whole, &v, (0, 0, 1280, 720), 24) < 50, "Vulkan draws what the CPU draws");
        }
        whole
    };
    let before = frame(&mut t);
    // right of the list, at the height of the card: nothing of the card ever shows there
    let beyond = ((list.x + list.width + 1.0) as u32, card.y as u32, 1279, (card.y + card.height) as u32);
    // the rows of the list where the card passes over them
    let over = ((list.x + 10.0) as u32, list.y as u32 + 4, (list.x + 60.0) as u32, (card.y + card.height) as u32 - 4);
    // (as drawn: a spring may swing a little below 0)
    let opacity = |t: &mut T| t.ui().motion_value(top, renderfi::MotionChannel::Opacity).0.clamp(0.0, 1.0);
    let x = |t: &mut T| t.ui().motion_value(top, renderfi::MotionChannel::TranslateX).0;
    // the drag: the card follows and fades with the distance
    let mut seen_over = 0;
    swipe(&mut t, top, 200.0, 10, |t, i| {
        assert!((x(t) - 20.0 * i as f32).abs() < 0.5, "it follows the pointer");
        assert!((opacity(t) - (1.0 - x(t) / width)).abs() < 0.01, "the opacity goes with the distance");
        let s = frame(t);
        assert_eq!(differ(&before, &s, beyond, 0), 0, "nothing shows right of the list");
        seen_over = seen_over.max(differ(&before, &s, over, 8));
        if i == 7 {
            let _ = s.save(std::path::Path::new("../../out/demo-loop-swipe-drag.png"));
        }
    });
    assert!(seen_over > 100, "the card draws over the rows of the list ({seen_over} pixels changed)");
    // let go: it flies on and fades fully, the opacity still a function of x
    let mut last = opacity(&mut t);
    for _ in 0..90 {
        t.turns(1);
        if !t.ui().is_displayed(top) {
            break;
        }
        let (o, at) = (opacity(&mut t), x(&mut t));
        assert!(o <= last + 0.001, "it only fades: {last} to {o}");
        assert!((o - (1.0 - at / width).max(0.0)).abs() < 0.02, "the opacity {o} goes with the distance {at}");
        last = o;
        let s = frame(&mut t);
        assert_eq!(differ(&before, &s, beyond, 0), 0, "nothing shows right of the list");
    }
    assert!(!t.ui().is_displayed(top), "the card is gone");
    assert!(last < 0.02, "it faded fully before it went: {last}");
    // the next card is the top one now: it moves up and takes the pointer
    let low = t.ui().node_to_screen(next).unwrap()[5];
    t.turns(30);
    let up = t.ui().node_to_screen(next).unwrap()[5];
    assert!(up < low - 4.0 && (up - home).abs() < 0.5, "the next card moved up from {low} to {up}");
    let s = frame(&mut t);
    assert_eq!(differ(&before, &s, beyond, 0), 0, "nothing is left right of the list");
    // a slow pull: it takes the pan, and springs back
    swipe(&mut t, next, -40.0, 20, |t, i| assert!(t.ui().motion_value(next, renderfi::MotionChannel::TranslateX).0 < 0.0 || i < 2, "the next card takes the pan"));
    t.turns(60);
    assert!(t.ui().is_displayed(next));
    assert_eq!(t.ui().motion_value(next, renderfi::MotionChannel::TranslateX).0, 0.0);
    t.save("swipe-next");
}

/// A short pull springs back to full opacity; with reduced motion a
/// throw takes the card away at once; a row pulled far goes, and the
/// rows under it close the gap.
#[test]
fn the_swipe_demo_springs_back_respects_reduced_motion_and_deletes_rows() {
    let mut t = T::open("input/swipe");
    let cards = t.ui().select("#stage .card").unwrap();
    let top = cards[2];
    swipe(&mut t, top, 60.0, 30, |_, _| {});
    t.turns(60);
    assert_eq!(t.ui().motion_value(top, renderfi::MotionChannel::TranslateX).0, 0.0);
    assert_eq!(t.ui().motion_value(top, renderfi::MotionChannel::Opacity).0, 1.0);
    assert!(t.ui().is_displayed(top));
    // reduced motion: the throw ends at once
    t.ui().set_reduced_motion(true);
    swipe(&mut t, top, 200.0, 4, |_, _| {});
    t.turns(2);
    assert!(!t.ui().is_displayed(top), "with reduced motion the card goes at once");
    t.ui().set_reduced_motion(false);
    // a row pulled far to the left goes; the next row takes its place
    let items = t.ui().select("#stage .item").unwrap();
    let fronts = t.ui().select("#stage .front").unwrap();
    let second = t.ui().screen_rect(items[1]).unwrap().y;
    swipe(&mut t, fronts[0], -220.0, 8, |_, _| {});
    t.turns(90);
    let left = t.ui().select("#stage .item").unwrap();
    assert_eq!(left.len(), 4, "the row went");
    assert_eq!(left[0], items[1]);
    assert!(t.ui().screen_rect(items[1]).unwrap().y < second - 50.0, "the next row moved up into its place");
    // the Delete button of an open row removes the row too
    swipe(&mut t, fronts[1], -120.0, 6, |_, _| {});
    t.turns(60);
    assert_eq!(t.ui().motion_value(fronts[1], renderfi::MotionChannel::TranslateX).0, -140.0, "the row is open");
    let delete = t.ui().select("#stage .act.danger").unwrap()[0];
    t.click(delete);
    t.turns(60);
    assert_eq!(t.ui().select("#stage .item").unwrap().len(), 3, "Delete removed a row");
}

/// The Code button hides the CSS and markup pane (the stage gets its
/// height) and shows it again; a drag on the bar above the pane makes it
/// taller, also with a finger.
#[test]
fn the_code_pane_hides_shows_and_resizes() {
    let mut t = T::open("text/scripts");
    let stage = t.ui().find("stage").unwrap();
    let code = t.ui().find("code").unwrap();
    let toggle = t.ui().find("code-toggle").unwrap();
    let tall = t.ui().screen_rect(stage).unwrap().height;
    assert!(t.ui().screen_rect(code).is_some_and(|r| r.height > 0.0), "the pane shows at first");

    t.click(toggle);
    // the switch taps the hand (a phone's haptic engine)
    assert_eq!(t.platform.haptic_calls(), [pf::Haptic::Selection]);
    // (a node with display: none has an empty box)
    assert!(t.ui().screen_rect(code).is_none_or(|r| r.height == 0.0), "the pane is hidden");
    assert!(t.ui().screen_rect(stage).unwrap().height > tall, "the stage took the room");

    t.click(toggle);
    let before = t.ui().screen_rect(code).expect("the pane shows again").height;

    // a finger drags the bar 80 px up: the pane is 80 px taller
    let bar = t.ui().find("code-handle").unwrap();
    let r = t.ui().screen_rect(bar).unwrap();
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    let window = t.window();
    let finger = |y: f32, phase| pf::Event::Pointer { window, x, y, phase, kind: pf::PointerKind::Touch, id: 7, button: pf::MouseButton::Left, mods: NONE };
    t.send([finger(y, pf::PointerPhase::Down)]);
    t.turns(1);
    for step in 1..=8 {
        t.send([finger(y - 10.0 * step as f32, pf::PointerPhase::Moved)]);
        t.turns(1);
    }
    t.send([finger(y - 80.0, pf::PointerPhase::Up)]);
    t.turns(2);
    let after = t.ui().screen_rect(code).unwrap().height;
    assert!((after - before - 80.0).abs() < 2.0, "the pane is {after}, was {before}");
}

/// The glass commands of the frame's list, with the nested lists.
fn glass_cmds(list: &rf_render::DisplayList) -> Vec<rf_render::Glass> {
    list.flatten().cmds.iter().filter_map(|c| if let rf_render::Cmd::Glass(g) = c { Some((**g).clone()) } else { None }).collect()
}

/// Liquid Glass: the card with renderfi's glass material, in every skin.
/// It has ten glasses (the large panel and its button, the capsule of
/// three buttons, the group of two drops, the four lenses of the
/// profiles, the lens whose size the slider sets, the tab bar); the drops of the group flow
/// together and part while their animation runs, and rest apart; Vulkan (when the machine has a device) and the
/// CPU draw the same picture: at most 1% of the pixels differ by more
/// than 6 of 255 (edges of text and of the pictures behind the bent rim).
/// Pictures: out/liquid-glass-<skin>-<vulkan|cpu>.png.
#[test]
fn the_liquid_glass_card_in_every_skin() {
    let mut gpu = rf_vulkan::VulkanRenderer::new(&rf_vulkan::VulkanOptions::default()).ok();
    if gpu.is_none() {
        eprintln!("NOTE: no Vulkan device: the CPU only");
    }
    let (w, h) = (1280u32, 720u32);
    let skins = [("default", Scheme::Dark), ("harbor", Scheme::Dark), ("liquid-glass", Scheme::Dark), ("liquid-glass", Scheme::Light), ("mono", Scheme::Dark), ("slate", Scheme::Dark), ("tokyo", Scheme::Dark)];
    for (skin, scheme) in skins {
        let name = format!("{skin}{}", if scheme == Scheme::Light { "-light" } else { "" });
        let mut t = T::open("effects/liquid-glass");
        t.skin(skin, scheme);
        t.turns(20);
        // the group's gaps over four seconds of its animation
        let (mut least, mut most) = (f32::MAX, f32::MIN);
        for _ in 0..40 {
            t.turns(12);
            let (list, _) = t.ui().prepare_frame(w as f32, h as f32);
            let found = glass_cmds(list);
            // (the bars of the Liquid Glass skin are glass too)
            assert!(if skin == "liquid-glass" { found.len() > 10 } else { found.len() == 10 }, "{name}: the panel and its button, the buttons, the group, four profiles, the sized lens and the tab bar: {}", found.len());
            let group = found.iter().find(|g| g.shapes.len() == 2).unwrap_or_else(|| panic!("{name}: the group of two drops"));
            assert_eq!(group.merge, 18.0);
            let gap = group.shapes[1].rect.x - (group.shapes[0].rect.x + group.shapes[0].rect.width);
            (least, most) = (least.min(gap), most.max(gap));
        }
        assert!(least < 0.0 && most > 60.0, "{name}: the drops touch and part: gaps from {least} to {most}");
        let (list, fonts) = t.ui().prepare_frame(w as f32, h as f32);
        let mut cpu = renderfi::Surface::new(w, h);
        rf_render::FatmapRenderer::new(0).render(list, fonts, &mut cpu, 1.0, 0xFF00_0000);
        std::fs::create_dir_all("../../out").ok();
        let _ = cpu.save(std::path::Path::new(&format!("../../out/liquid-glass-{name}-cpu.png")));
        if let Some(gpu) = &mut gpu {
            let v = gpu.render_to_surface(list, fonts, w, h, 1.0, 0xFF00_0000).expect("Vulkan renders");
            let _ = v.save(std::path::Path::new(&format!("../../out/liquid-glass-{name}-vulkan.png")));
            let far = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).filter(|&(x, y)| {
                let (a, b) = (v.pixel(x, y), cpu.pixel(x, y));
                (0..3).any(|k| ((a >> (k * 8)) & 0xFF).abs_diff((b >> (k * 8)) & 0xFF) > 6)
            });
            let far = far.count();
            assert!(far * 100 <= (w * h) as usize, "{name}: {far} pixels differ between Vulkan and the CPU");
        }
    }
}

/// The controls of the Liquid Glass demo in the window loop (their
/// signals): Clear turns
/// all of its glass to the Clear variant (no adapting tint, a dimming
/// fill) and Regular back; the Light slider turns the light of every
/// glass; the panel's button opens a popover that comes by bending the
/// light (its presence grows from 0 to 1) and closes it again; the panel
/// is large enough to spill and the small lenses are not.
#[test]
fn the_liquid_glass_demo_shows_its_controls() {
    let (w, h) = (1280.0, 720.0);
    let mut t = T::open("effects/liquid-glass");
    t.turns(5);
    let scene = t.node(".scene");
    let glass = |t: &mut T| glass_cmds(t.ui().prepare_frame(w, h).0);
    let before = glass(&mut t);
    let boxes: Vec<_> = before.iter().map(|g| g.shapes.iter().map(|s| s.rect).collect::<Vec<_>>()).collect();
    assert_eq!(before.len(), 10, "the glass of the demo: {boxes:?}");
    let panel = before.iter().find(|g| g.shapes[0].rect.width == 150.0).expect("the panel").clone();
    assert!(panel.spill_amount() > 0.0 && before.iter().filter(|g| g.shapes[0].rect.width == 58.0).all(|g| g.spill_amount() == 0.0), "the panel spills, the lenses not");
    // Clear, then Regular (the segmented control writes the signal lg.variant)
    t.ui().set_data("lg.variant", "clear");
    t.turns(3);
    assert!(t.ui().has_class(scene, "clear"));
    let now = glass(&mut t);
    let panel_now = now.iter().find(|g| g.shapes[0].rect.width == 150.0).unwrap();
    assert_eq!(panel_now.adapt, 0.0, "Clear glass does not adapt");
    t.ui().set_data("lg.variant", "regular");
    t.turns(3);
    assert!(!t.ui().has_class(scene, "clear"));
    // the light: the Light slider writes lg.angle
    t.ui().set_data("lg.angle", 180.0);
    t.turns(5);
    let lights: Vec<f32> = glass(&mut t).iter().map(|g| g.light).collect();
    assert!(lights.iter().all(|&l| (l - before[0].light).abs() > 90.0), "the light turned: {lights:?} from {}", before[0].light);
    // the popover comes by bending the light, and goes
    t.ui().set_data("lg.open", true);
    let mut presences = Vec::new();
    for _ in 0..20 {
        t.turns(1);
        let p = glass(&mut t).iter().find(|g| g.shapes[0].rect.width == 190.0).map(|g| g.presence);
        presences.push(p.unwrap_or(0.0));
    }
    assert!(presences[0] < 0.6 && presences.windows(2).all(|w| w[1] >= w[0] - 1e-6) && *presences.last().unwrap() == 1.0, "the popover materializes: {presences:?}");
    t.ui().set_data("lg.open", false);
    t.turns(30);
    assert!(!glass(&mut t).iter().any(|g| g.shapes[0].rect.width == 190.0), "the popover went");
}

/// A click on the Open button of the Liquid Glass panel opens the popover.
/// (The open popover lies over the button, as it does in a browser.)
#[test]
fn the_open_button_of_the_liquid_glass_demo_opens_the_popover() {
    let mut t = T::open("effects/liquid-glass");
    t.turns(5);
    let open = t.node(".panel .open");
    assert!(t.ui().select("#stage .popover-glass").unwrap().is_empty());
    // the panel (glass: a stacking context in the flow) is drawn over the
    // feed of photos (absolute, before it), so the press reaches the button
    let r = t.ui().screen_rect(open).unwrap();
    let hit = t.ui().hit_test(r.x + r.width / 2.0, r.y + r.height / 2.0);
    let ui = t.ui();
    assert!(std::iter::successors(hit, |&n| ui.context().node(n).and_then(|n| n.parent)).any(|n| n == open), "the button is on top");
    t.click(open);
    t.turns(5);
    assert_eq!(t.ui().select("#stage .popover-glass").unwrap().len(), 1, "the popover opened");
}

/// The switches of the widgets demo in the window loop, with the pointer
/// as the backends send it (a press, a few frames, a release): in every
/// skin the knob slides over several frames to the place of a switch that
/// is on, and the picture changes in each of those frames.
#[test]
fn a_switch_slides_in_the_window_loop_in_every_skin() {
    for name in ["default", "harbor", "mono", "slate", "tokyo", "liquid-glass"] {
        let mut t = T::open("widgets/checkbox");
        t.skin(name, Scheme::Dark);
        t.turns(30);
        let off = t.node("toggle:not([checked]):not([disabled])");
        let on = t.node("toggle[checked]:not([disabled])");
        let look = |t: &mut T, toggle: NodeId| {
            let track = t.ui().context().node(toggle).unwrap().children[0];
            let knob = t.ui().context().node(track).unwrap().children[0];
            t.ui().screen_rect(knob).unwrap().x - t.ui().screen_rect(track).unwrap().x
        };
        let (start, end) = (look(&mut t, off), look(&mut t, on));
        let r = t.ui().screen_rect(off).unwrap();
        let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
        let window = t.window();
        let press = |pressed| pf::Event::PointerButton { window, x, y, button: pf::MouseButton::Left, pressed, mods: NONE };
        t.send([pf::Event::PointerMoved { window, x, y }, press(true)]);
        t.turns(5);
        t.send([press(false)]);
        let (mut xs, mut pictures) = (Vec::new(), Vec::new());
        for _ in 0..30 {
            t.turns(1);
            xs.push(look(&mut t, off));
            let r = t.ui().screen_rect(off).unwrap();
            let s = t.ui().render(1280, 720, 1.0);
            let row = (r.y + r.height / 2.0) as u32;
            pictures.push((r.x as u32..(r.x + r.width) as u32).map(|x| s.pixel(x, row)).collect::<Vec<u32>>());
        }
        assert_eq!(*xs.last().unwrap(), end, "{name}: it ends as a switch that is on: {xs:?}");
        let moving = xs.iter().filter(|&&x| x > start + 0.5 && x < end - 0.5).count();
        assert!(moving >= 4, "{name}: the knob slides over several frames: {xs:?}");
        assert!(xs.windows(2).all(|w| w[1] >= w[0] - 1e-3), "{name}: one way: {xs:?}");
        // each frame of the slide shows a new picture of the switch
        assert!(pictures.windows(2).take(moving).all(|w| w[0] != w[1]), "{name}: the picture moves with the knob");
    }
}

/// The reference scene of the Liquid Glass skin (`effects/glass-reference`):
/// a tab bar over a photo, and a round button and a search field at the
/// three levels of glass, light and dark, as iOS 26 shows them. Each part
/// is one glass; Vulkan (when the machine has a device) and the CPU draw
/// the same picture (at most 1% of the pixels differ by more than 8 of
/// 255). Pictures at twice the size, to set next to the screenshots of
/// iOS: out/glass-reference-<cpu|vulkan>.png.
#[test]
fn the_glass_reference_scene() {
    let mut gpu = rf_vulkan::VulkanRenderer::new(&rf_vulkan::VulkanOptions::default()).ok();
    if gpu.is_none() {
        eprintln!("NOTE: no Vulkan device: the CPU only");
    }
    let (w, h, scale) = (1280u32, 1100u32, 2.0);
    let mut t = T::open("effects/glass-reference");
    t.skin("liquid-glass", Scheme::Light);
    t.turns(30);
    let (list, fonts) = t.ui().prepare_frame(w as f32, h as f32);
    // two tab bars, and a round button and a search field six times
    let found = glass_cmds(list);
    let ours = found.iter().filter(|g| g.shapes[0].rect.height == 64.0 || g.shapes[0].rect.height == 46.0).count();
    let boxes: Vec<_> = found.iter().map(|g| g.shapes[0].rect).collect();
    assert_eq!(ours, 14, "the glass of the scene: {boxes:?}");
    let (pw, ph) = ((w as f32 * scale) as u32, (h as f32 * scale) as u32);
    let mut cpu = renderfi::Surface::new(pw, ph);
    rf_render::FatmapRenderer::new(0).render(list, fonts, &mut cpu, scale, 0xFF00_0000);
    std::fs::create_dir_all("../../out").ok();
    let _ = cpu.save(std::path::Path::new("../../out/glass-reference-cpu.png"));
    if let Some(gpu) = &mut gpu {
        let v = gpu.render_to_surface(list, fonts, pw, ph, scale, 0xFF00_0000).expect("Vulkan renders");
        let _ = v.save(std::path::Path::new("../../out/glass-reference-vulkan.png"));
        let far = (0..ph).flat_map(|y| (0..pw).map(move |x| (x, y))).filter(|&(x, y)| {
            let (a, b) = (v.pixel(x, y), cpu.pixel(x, y));
            (0..3).any(|k| ((a >> (k * 8)) & 0xFF).abs_diff((b >> (k * 8)) & 0xFF) > 8)
        });
        let far = far.count();
        assert!(far * 100 <= (pw * ph) as usize, "{far} pixels differ between Vulkan and the CPU");
    }
}

/// Pictures of the glass of the Liquid Glass skin to look at, dark and
/// light, at twice the size: the Liquid Glass demo, and the two dialogs
/// of the dialog demo (a window with a title bar and a modal alert:
/// glass with rounded corners, no crease), at 1x, 1.5x and 2x:
/// out/glass-<what>-<scheme>-<scale>x-<vulkan|cpu>.png.
#[test]
fn pictures_of_the_glass_of_liquid_glass() {
    let mut gpu = rf_vulkan::VulkanRenderer::new(&rf_vulkan::VulkanOptions::default()).ok();
    let (w, h) = (1280u32, 1100u32);
    std::fs::create_dir_all("../../out").ok();
    // (at the scales of desktops and phones; the CPU too)
    let mut shot = |t: &mut T, name: &str| {
        let (list, fonts) = t.ui().prepare_frame(w as f32, h as f32);
        for scale in [1.0f32, 1.5, 2.0] {
            let (pw, ph) = ((w as f32 * scale) as u32, (h as f32 * scale) as u32);
            if let Some(g) = &mut gpu {
                let v = g.render_to_surface(list, fonts, pw, ph, scale, 0xFF00_0000).expect("Vulkan renders");
                let _ = v.save(std::path::Path::new(&format!("../../out/glass-{name}-{scale}x-vulkan.png")));
            }
            let mut cpu = renderfi::Surface::new(pw, ph);
            rf_render::FatmapRenderer::new(0).render(list, fonts, &mut cpu, scale, 0xFF00_0000);
            let _ = cpu.save(std::path::Path::new(&format!("../../out/glass-{name}-{scale}x-cpu.png")));
        }
    };
    for scheme in [Scheme::Dark, Scheme::Light] {
        let side = if scheme == Scheme::Light { "light" } else { "dark" };
        let mut t = T::open("effects/liquid-glass");
        t.skin("liquid-glass", scheme);
        t.turns(20);
        shot(&mut t, &format!("demo-{side}"));
        let mut t = T::open("widgets/dialog");
        t.skin("liquid-glass", scheme);
        let open = t.node(".try");
        t.click(open);
        t.turns(30);
        shot(&mut t, &format!("dialog-{side}"));
        let mut t = T::open("widgets/dialog");
        t.skin("liquid-glass", scheme);
        let open = t.node(".primary");
        t.click(open);
        t.turns(30);
        shot(&mut t, &format!("alert-{side}"));
    }
}
