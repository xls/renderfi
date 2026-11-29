//! The platform skins (Harbor on macOS, Slate on Windows) and the others:
//! the switch slides in every skin (and its track fades in the platform
//! skins), and flips at once with
//! reduced motion; menus and lists that pop up are glass (they blur what
//! is behind them, on the CPU and on Vulkan); the focus ring of Harbor has
//! the metrics of macOS; the system's accent color reaches the controls.

use renderfi::{NodeId, Ui};
use rf_testkit::{TestApp, css, id};
use rf_widgets::skin::{self, Scheme, Skin};
use rf_widgets::Widgets;

/// A page with widgets in a skin and side.
fn page(skin: Skin, scheme: Scheme, markup: &str, size: (f32, f32)) -> TestApp<Widgets> {
    let mut ui = TestApp::widgets_ui();
    skin::set(&mut ui, skin).expect("the skin parses");
    let mut t = TestApp::with_widgets(ui, markup, size);
    skin::set_scheme(&mut t.ui, scheme);
    t.settle();
    t
}

fn child(ui: &Ui, n: NodeId, i: usize) -> NodeId {
    ui.context().node(n).unwrap().children[i]
}

/// The knob's left edge in its track, and the track's color.
fn knob(t: &TestApp<Widgets>) -> (f32, u32) {
    let tg = t.node(&id("tg"));
    let track = child(&t.ui, tg, 0);
    let knob = child(&t.ui, track, 0);
    let (k, r) = (t.ui.screen_rect(knob).unwrap(), t.ui.screen_rect(track).unwrap());
    (k.x - r.x, t.ui.layout(track).unwrap().style.paint.background)
}

const SWITCH: &str = r#"<box style="padding: 20"><toggle id="tg">Snap</toggle></box>"#;

/// Click the switch and record the knob for `frames` frames of 1/60 s.
fn flip(t: &mut TestApp<Widgets>, frames: usize) -> Vec<(f32, u32)> {
    t.set_step(1.0 / 60.0);
    t.click(id("tg"));
    let mut seen = vec![knob(t)];
    for _ in 0..frames {
        t.tick();
        seen.push(knob(t));
    }
    seen
}

#[test]
fn the_switch_slides_and_fades_in_every_skin() {
    for skin in Skin::ALL {
        for scheme in [Scheme::Dark, Scheme::Light] {
            let what = format!("{} {}", skin.name(), scheme.class());
            let mut t = page(skin, scheme, SWITCH, (200.0, 60.0));
            let (start, off) = knob(&t);
            let seen = flip(&mut t, 30);
            let (end, on) = *seen.last().unwrap();
            assert!(end > start + 5.0, "{what}: the knob moves right: {start} -> {end}");
            assert_ne!(off, on, "{what}: the track changes its color");
            // between: several places on the way, each a step further
            let xs: Vec<f32> = seen.iter().map(|s| s.0).collect();
            let between = xs.iter().filter(|&&x| x > start + 0.5 && x < end - 0.5).count();
            assert!(between >= 4, "{what}: the knob slides, it does not jump: {xs:?}");
            assert!(xs.windows(2).all(|w| w[1] >= w[0] - 1e-3), "{what}: the knob never goes back: {xs:?}");
            // no single frame takes more than half of the way
            assert!(xs.windows(2).all(|w| w[1] - w[0] < (end - start) * 0.5), "{what}: smooth steps: {xs:?}");
            // the platform skins fade the track: a color that is neither the
            // old one nor the new one (the default look changes only
            // positions, so a theme switch shows at once)
            if matches!(skin, Skin::Harbor | Skin::Slate) {
                assert!(seen.iter().any(|s| s.1 != off && s.1 != on), "{what}: the track color fades: {:x?}", seen.iter().map(|s| s.1).collect::<Vec<_>>());
            }
            // and back
            let back = flip(&mut t, 30);
            assert_eq!(back.last().unwrap().0, start, "{what}: the knob comes back");
            assert!(!t.ui.is_animating(), "{what}: the transition ends");
        }
    }
}

#[test]
fn with_reduced_motion_the_switch_flips_at_once() {
    for skin in Skin::ALL {
        let mut t = page(skin, Scheme::Dark, SWITCH, (200.0, 60.0));
        t.ui.set_reduced_motion(true);
        t.settle();
        let (start, off) = knob(&t);
        let seen = flip(&mut t, 2);
        let (end, on) = seen[0];
        assert!(end > start + 5.0 && on != off, "{}: at its end in the first frame: {seen:?}", skin.name());
        assert_eq!(seen[0], seen[2], "{}: nothing moves after", skin.name());
    }
}

/// Stripes of black and white, four pixels each, with a select over them.
const GLASS: &str = r#"
<box style="width: 400; height: 300; padding: 20; background-image: repeating-linear-gradient(90deg, #000000 0px, #000000 4px, #ffffff 4px, #ffffff 8px)">
  <select id="sel" value="b" style="width: 160">
    <option value="a">Apples</option>
    <option value="b">Bananas</option>
    <option value="c">Cherries</option>
  </select>
</box>"#;

/// The brightness of the pixels of row `y` from `x0` to `x1`: the lowest
/// and the highest.
fn spread(px: impl Fn(u32, u32) -> u32, y: u32, x0: u32, x1: u32) -> (u32, u32) {
    let light = |p: u32| ((p >> 16) & 0xFF) + ((p >> 8) & 0xFF) + (p & 0xFF);
    let v: Vec<u32> = (x0..x1).map(|x| light(px(x, y))).collect();
    (*v.iter().min().unwrap(), *v.iter().max().unwrap())
}

#[test]
fn menus_are_glass_on_the_cpu_and_on_vulkan() {
    let gpu = match rf_vulkan::VulkanRenderer::new(&rf_vulkan::VulkanOptions::default()) {
        Ok(g) => Some(g),
        Err(e) => {
            eprintln!("SKIPPED (Vulkan only): no Vulkan device ({e})");
            None
        }
    };
    let mut gpu = gpu;
    for skin in [Skin::Harbor, Skin::Slate] {
        for scheme in [Scheme::Dark, Scheme::Light] {
            let what = format!("{} {}", skin.name(), scheme.class());
            let mut t = page(skin, scheme, GLASS, (400.0, 300.0));
            t.click(id("sel"));
            t.settle();
            let popup = t.node(&css("popup"));
            let style = &t.ui.layout(popup).unwrap().style;
            let backdrop = style.paint.effects.as_deref().map(|e| e.backdrop.clone());
            assert!(backdrop.is_some_and(|b| !b.is_none()), "{what}: the popup has a backdrop filter");
            let r = t.ui.screen_rect(popup).unwrap();
            // the top padding of the list: no text, no chosen row
            let (y, x0, x1) = ((r.y + 2.0) as u32, (r.x + 12.0) as u32, (r.x + r.width - 12.0) as u32);
            let (w, h) = (400, 300);
            let cpu = t.ui.render(w, h, 1.0);
            let mut pictures = vec![("CPU", cpu)];
            if let Some(g) = gpu.as_mut() {
                let (list, fonts) = t.ui.prepare_frame(w as f32, h as f32);
                pictures.push(("Vulkan", g.render_to_surface(list, fonts, w, h, 1.0, 0xFF00_0000).expect("Vulkan renders")));
            }
            for (name, s) in &pictures {
                let (lo, hi) = spread(|x, y| s.pixel(x, y), y, x0, x1);
                // the stripes are blurred to one gray: no black or white stripes come through
                assert!(hi - lo < 30, "{what}, {name}: the glass blurs the stripes: {lo}..{hi}");
                // and what is behind shows: not the flat tint alone
                let (blo, bhi) = spread(|x, y| s.pixel(x, y), y, (r.x + r.width + 4.0) as u32, (r.x + r.width + 40.0) as u32);
                assert!(bhi - blo > 300, "{what}, {name}: the stripes next to the list are sharp: {blo}..{bhi}");
            }
            // without the filter the stripes come through the tint
            skin::set_css(&mut t.ui, &format!("{}\npopup {{ backdrop-filter: none }}", skin.css())).unwrap();
            t.settle();
            let flat = t.ui.render(w, h, 1.0);
            let (lo, hi) = spread(|x, y| flat.pixel(x, y), y, x0, x1);
            assert!(hi - lo >= 30, "{what}: without the filter the stripes show through the tint: {lo}..{hi}");
        }
    }
}

#[test]
fn the_focus_ring_of_harbor_is_three_points_of_the_accent_at_half_alpha() {
    let mut t = page(Skin::Harbor, Scheme::Dark, r#"<box style="padding: 20; gap: 8"><button id="b"><text>OK</text></button><input id="i"/></box>"#, (300.0, 120.0));
    t.ui.set_system_accent(Some(0xFFFF_2D55));
    t.settle();
    t.key(renderfi::Key::Tab);
    t.settle();
    assert!(t.is_focused(&id("b")), "the keyboard put the focus on the button");
    let b = t.node(&id("b"));
    let shadows = t.ui.layout(b).unwrap().style.paint.deco.as_ref().map(|d| d.shadows.clone()).unwrap_or_default();
    let ring = shadows.iter().find(|s| !s.inset && s.spread == 3.0).unwrap_or_else(|| panic!("a ring of 3: {shadows:?}"));
    assert_eq!((ring.dx, ring.dy, ring.blur), (0.0, 0.0, 0.0), "the ring is sharp and around the button");
    assert_eq!(ring.color, 0x80FF_2D55, "the accent at half alpha");
    // a push button is 20 high with a radius of 5
    let l = t.ui.layout(b).unwrap();
    assert_eq!((l.rect.height, l.style.paint.border_radius), (20.0, 5.0));
}

#[test]
fn the_system_accent_reaches_the_platform_skins() {
    let markup = r#"<box style="padding: 20"><toggle id="tg" checked>On</toggle></box>"#;
    let track = |t: &TestApp<Widgets>| t.ui.layout(child(&t.ui, t.node(&id("tg")), 0)).unwrap().style.paint.background;
    // Harbor: the accent as it is; the graphite accent too
    let mut t = page(Skin::Harbor, Scheme::Dark, markup, (200.0, 60.0));
    assert_eq!(track(&t), 0xFF0A_84FF, "macOS blue without a system accent");
    for accent in [0xFFFF_2D55u32, 0xFF8C_8C8C] {
        t.ui.set_system_accent(Some(accent));
        t.settle();
        assert_eq!(track(&t), accent);
    }
    t.ui.set_system_accent(None);
    t.settle();
    assert_eq!(track(&t), 0xFF0A_84FF, "back to the skin's own blue");
    // Slate: a lighter shade on the dark side, a darker one on the light side
    let mut t = page(Skin::Slate, Scheme::Dark, markup, (200.0, 60.0));
    t.ui.set_system_accent(Some(0xFF00_78D4));
    t.settle();
    let dark = track(&t);
    skin::set_scheme(&mut t.ui, Scheme::Light);
    t.settle();
    let light = track(&t);
    let sum = |c: u32| ((c >> 16) & 0xFF) + ((c >> 8) & 0xFF) + (c & 0xFF);
    assert!(sum(dark) > sum(0xFF00_78D4) && sum(light) < sum(0xFF00_78D4), "{dark:x} {light:x}");
    // the other skins keep their own accent
    let mut t = page(Skin::Default, Scheme::Dark, markup, (200.0, 60.0));
    let own = track(&t);
    t.ui.set_system_accent(Some(0xFFFF_2D55));
    t.settle();
    assert_eq!(track(&t), own);
}

/// Where the white knob is drawn in the middle row of the track: the mean
/// x of its pixels, from the left edge of the track.
fn knob_drawn(px: impl Fn(u32, u32) -> u32, track: renderfi::Rect, scale: f32) -> f32 {
    let y = ((track.y + track.height / 2.0) * scale) as u32;
    let (mut sum, mut n) = (0.0, 0.0);
    for x in (track.x * scale) as u32..((track.x + track.width) * scale) as u32 {
        let p = px(x, y);
        if ((p >> 16) & 0xFF) > 0xF0 && ((p >> 8) & 0xFF) > 0xF0 && (p & 0xFF) > 0xF0 {
            sum += x as f32;
            n += 1.0;
        }
    }
    assert!(n > 0.0, "the knob is drawn");
    (sum / n) / scale - track.x
}

/// The pictures follow the knob frame by frame: the CPU renderer that
/// draws only the changed parts (as a window does) and Vulkan.
#[test]
fn the_pictures_of_the_switch_move_frame_by_frame() {
    let mut gpu = rf_vulkan::VulkanRenderer::new(&rf_vulkan::VulkanOptions::default()).map_err(|e| eprintln!("SKIPPED (Vulkan only): no Vulkan device ({e})")).ok();
    for (scheme, scale) in [(Scheme::Dark, 1.0), (Scheme::Light, 1.0), (Scheme::Dark, 2.0)] {
        let mut t = page(Skin::Harbor, scheme, SWITCH, (200.0, 60.0));
        // (a Retina screen: boxes snap to its pixel grid)
        t.ui.set_pixel_scale(scale);
        let (w, h) = ((200.0 * scale) as u32, (60.0 * scale) as u32);
        let mut steps = rf_render::FatmapRenderer::new(0);
        let mut kept = renderfi::Surface::new(w, h);
        let track = t.ui.screen_rect(child(&t.ui, t.node(&id("tg")), 0)).unwrap();
        let mut draw = |t: &mut TestApp<Widgets>| {
            let (list, fonts) = t.ui.prepare_frame(200.0, 60.0);
            steps.render_changes(list, fonts, &mut kept, scale, 0xFF00_0000);
            let cpu = knob_drawn(|x, y| kept.pixel(x, y), track, scale);
            let vk = gpu.as_mut().map(|g| {
                let s = g.render_to_surface(list, fonts, w, h, scale, 0xFF00_0000).expect("Vulkan renders");
                knob_drawn(|x, y| s.pixel(x, y), track, scale)
            });
            (cpu, vk)
        };
        let start = draw(&mut t);
        t.set_step(1.0 / 60.0);
        t.click(id("tg"));
        let mut seen = vec![draw(&mut t)];
        for _ in 0..20 {
            t.tick();
            seen.push(draw(&mut t));
        }
        let end = *seen.last().unwrap();
        assert!(end.0 > start.0 + 8.0, "{scheme:?} x{scale}: the knob is drawn further right: {start:?} -> {end:?}");
        let between = seen.iter().filter(|s| s.0 > start.0 + 1.0 && s.0 < end.0 - 1.0).count();
        assert!(between >= 4, "{scheme:?} x{scale}: the CPU pictures show the knob on its way: {seen:?}");
        for (cpu, vk) in &seen {
            if let Some(vk) = vk {
                assert!((cpu - vk).abs() < 1.0, "{scheme:?} x{scale}: Vulkan draws the knob where the CPU does: {seen:?}");
            }
        }
    }
}
