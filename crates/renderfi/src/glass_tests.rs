//! The glass material on the UI side (glass.rs): `material: liquid-glass`
//! and the `glass-` properties in the display list, glass groups
//! (`glass-merge`) and transitions.

use crate::Ui;
use rf_render::{Cmd, FilterOp, Glass, Rect};

/// A UI with `markup` as the root, laid out in a 400 x 300 window.
fn ui_with(css: &str, markup: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", css).unwrap();
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(400.0, 300.0);
    ui
}

/// The glass commands of the next frame, in drawing order, and how many
/// `Cmd::Backdrop` it has.
fn glasses(ui: &mut Ui) -> (Vec<Glass>, usize) {
    ui.update(400.0, 300.0);
    let flat = ui.display_list().flatten();
    let glass = flat.cmds.iter().filter_map(|c| if let Cmd::Glass(g) = c { Some((**g).clone()) } else { None }).collect();
    (glass, flat.cmds.iter().filter(|c| matches!(c, Cmd::Backdrop { .. })).count())
}

const PANEL: &str = r#"<box id="page" style="width: 400; height: 300; background-color: #204060">
       <box id="panel" class="panel" style="width: 200; height: 100">
         <text id="t" text="label"/>
       </box>
     </box>"#;

#[test]
fn the_material_is_one_glass_command_with_the_box_as_its_shape() {
    let mut ui = ui_with(".panel { material: liquid-glass; border-radius: 20; backdrop-filter: blur(12px) saturate(1.8); background-color: #ffffff20; color: #101010 }", PANEL);
    let (found, backdrops) = glasses(&mut ui);
    assert_eq!((found.len(), backdrops), (1, 0), "the backdrop-filter is the filter of the glass");
    let g = &found[0];
    assert_eq!((g.shapes.len(), g.shapes[0].rect, g.shapes[0].radii), (1, Rect::new(0.0, 0.0, 200.0, 100.0), [20.0; 4]));
    assert!(matches!(g.filter[..], [FilterOp::Blur(_), FilterOp::Color(_)]), "{:?}", g.filter);
    // the defaults, and a light tint under dark text
    assert_eq!((g.refraction, g.edge, g.dispersion, g.highlight, g.light, g.adapt, g.shade, g.merge), (1.0, None, 0.15, 0.6, -45.0, 0.5, 0.25, 0.0));
    assert_eq!((g.profile, g.thickness, g.elevation), (rf_render::GlassProfile::Squircle, None, 45.0));
    assert_eq!(g.tint, 0x24FF_FFFF);
    assert_eq!(g.cache, Some(ui.find("panel").unwrap().0), "the node is the cache key");
    // the glass comes before the node's own background
    let flat = ui.display_list().flatten();
    let at = flat.cmds.iter().position(|c| matches!(c, Cmd::Glass(_))).unwrap();
    assert!(matches!(&flat.cmds[at + 1], Cmd::Rect { rect, .. } if rect.width == 200.0), "{:?}", flat.cmds[at + 1]);

    // light text: a dark tint. No backdrop-filter: a clear glass
    let mut ui = ui_with(".panel { material: liquid-glass; color: #f0f0f0 }", PANEL);
    let (found, _) = glasses(&mut ui);
    assert_eq!((found[0].tint, found[0].filter.len()), (0x3310_1114, 0));

    // without the material nothing changes: a plain backdrop
    let mut ui = ui_with(".panel { glass-edge: 20px; backdrop-filter: blur(4px) }", PANEL);
    assert_eq!((glasses(&mut ui).0.len(), glasses(&mut ui).1), (0, 1));
    // and a node that is not visible draws no glass
    let mut ui = ui_with(".panel { material: liquid-glass; visibility: hidden }", PANEL);
    assert!(glasses(&mut ui).0.is_empty());
}

#[test]
fn the_glass_properties_are_read() {
    let css = ".panel { material: liquid-glass; glass-refraction: 0.8; glass-edge: 18px; glass-dispersion: 0.3; glass-highlight: 1.2; glass-light-angle: 0.25turn; \
               glass-tint: #ff000080; glass-adapt: 0; glass-shade: 0.5; border-radius: 10px 20px 30px 40px }";
    let mut ui = ui_with(css, PANEL);
    let g = glasses(&mut ui).0.remove(0);
    assert_eq!((g.refraction, g.edge, g.dispersion, g.highlight, g.light, g.tint, g.adapt, g.shade), (0.8, Some(18.0), 0.3, 1.2, 90.0, 0x80FF_0000, 0.0, 0.5));
    assert_eq!(g.shapes[0].radii, [10.0, 20.0, 30.0, 40.0]);
    // the lens and the light over it
    let css = ".panel { material: liquid-glass; glass-profile: lip; glass-thickness: 9px; glass-light-elevation: 0.125turn }";
    let g = glasses(&mut ui_with(css, PANEL)).0.remove(0);
    assert_eq!((g.profile, g.thickness, g.elevation), (rf_render::GlassProfile::Lip, Some(9.0), 45.0));
    for (text, profile) in [("circle", rf_render::GlassProfile::Circle), ("Concave", rf_render::GlassProfile::Concave), ("squircle", rf_render::GlassProfile::Squircle)] {
        let g = glasses(&mut ui_with(&format!(".panel {{ material: liquid-glass; glass-profile: {text}; glass-thickness: auto; glass-light-elevation: 120deg }}"), PANEL)).0.remove(0);
        assert_eq!((g.profile, g.thickness, g.elevation), (profile, None, 90.0), "{text}");
    }
    // custom properties, as a skin sets them for all its glass
    let css = ":root { --light: 120deg; --edge: 6px } .panel { material: liquid-glass; glass-light-angle: var(--light); glass-edge: var(--edge); glass-tint: none }";
    let mut ui = ui_with(css, PANEL);
    let g = glasses(&mut ui).0.remove(0);
    assert_eq!((g.light, g.edge, g.tint), (120.0, Some(6.0), 0));
    // a value that cannot be read: a warning, and the default
    let mut ui = ui_with(".panel { material: liquid-glass; glass-refraction: lots; glass-edge: 50%; glass-shade: 0.4; glass-profile: wavy; glass-thickness: 10% }", PANEL);
    let g = glasses(&mut ui).0.remove(0);
    assert_eq!((g.refraction, g.edge, g.shade, g.profile, g.thickness), (1.0, None, 0.4, rf_render::GlassProfile::Squircle, None));
    let warnings = ui.take_warnings();
    assert!(warnings.iter().any(|w| w.contains("glass-refraction: 'lots'")) && warnings.iter().any(|w| w.contains("glass-edge: '50%'")), "{warnings:?}");
    assert!(warnings.iter().any(|w| w.contains("glass-profile: 'wavy'")) && warnings.iter().any(|w| w.contains("glass-thickness: '10%'")), "{warnings:?}");
}

const GROUP: &str = r#"<box id="page" style="width: 400; height: 300; background-color: #204060">
       <box id="bar" class="bar" style="position: absolute; left: 20; top: 30; width: 300; height: 60">
         <box id="a" class="drop" style="position: absolute; left: 0; top: 0; width: 60; height: 60"/>
         <box id="b" class="drop" style="position: absolute; left: 70; top: 0; width: 60; height: 60"/>
         <box id="plain" style="position: absolute; left: 140; top: 0; width: 60; height: 60; background-color: #ffffff"/>
         <box id="c" class="drop wide" style="position: absolute; left: 210; top: 10; width: 80; height: 40"/>
       </box>
     </box>"#;

const DROPS: &str = ".drop { material: liquid-glass; border-radius: 30; backdrop-filter: blur(6px); glass-refraction: 0.7 } .wide { border-radius: 20; glass-refraction: 0.1 }";

#[test]
fn a_glass_group_draws_its_children_as_one_glass() {
    // without a group: a glass for each child
    let mut ui = ui_with(DROPS, GROUP);
    assert_eq!(glasses(&mut ui).0.len(), 3);

    let mut ui = ui_with(&format!("{DROPS} .bar {{ glass-merge: 16px }}"), GROUP);
    let (found, backdrops) = glasses(&mut ui);
    assert_eq!((found.len(), backdrops), (1, 0), "one glass for the group");
    let g = &found[0];
    let rects: Vec<Rect> = g.shapes.iter().map(|s| s.rect).collect();
    assert_eq!(rects, [Rect::new(20.0, 30.0, 60.0, 60.0), Rect::new(90.0, 30.0, 60.0, 60.0), Rect::new(230.0, 40.0, 80.0, 40.0)], "the children with the material, where they are drawn");
    assert_eq!((g.shapes[0].radii, g.shapes[2].radii), ([30.0; 4], [20.0; 4]));
    // the reach, the numbers and the filter of the first child, the group's key
    assert_eq!((g.merge, g.refraction, g.filter.len(), g.cache), (16.0, 0.7, 1, Some(ui.find("bar").unwrap().0)));
    // the group's glass is drawn before the children
    let flat = ui.display_list().flatten();
    let glass_at = flat.cmds.iter().position(|c| matches!(c, Cmd::Glass(_))).unwrap();
    let plain_at = flat.cmds.iter().position(|c| matches!(c, Cmd::Rect { rect, .. } if rect.x == 160.0)).expect("the plain child");
    assert!(glass_at < plain_at);

    // a group without a child of glass draws nothing; `glass-merge: 0` is a group with a plain union
    let mut ui = ui_with(".bar { glass-merge: 16px }", GROUP);
    assert!(glasses(&mut ui).0.is_empty());
    let mut ui = ui_with(&format!("{DROPS} .bar {{ glass-merge: 0 }}"), GROUP);
    let (found, _) = glasses(&mut ui);
    assert_eq!((found.len(), found[0].shapes.len(), found[0].merge), (1, 3, 0.0));
    // a hidden child is no shape
    let mut ui = ui_with(&format!("{DROPS} .bar {{ glass-merge: 16px }} #b {{ display: none }}"), GROUP);
    assert_eq!(glasses(&mut ui).0[0].shapes.len(), 2);
}

#[test]
fn the_shapes_of_a_group_follow_the_children_that_move() {
    let css = format!("{DROPS} .bar {{ glass-merge: 16px }} #b {{ transition: translate 100ms linear, scale 100ms linear }} #b.away {{ translate: 100px 0 }} #b.small {{ scale: 0.5 }}");
    let mut ui = ui_with(&css, GROUP);
    let b = ui.find("b").unwrap();
    let x_of = |ui: &mut Ui| glasses(ui).0[0].shapes[1].rect.x;
    assert_eq!(x_of(&mut ui), 90.0);
    // the child moves away: in every frame the group has its box of that frame
    ui.toggle_class(b, "away").unwrap();
    ui.update(400.0, 300.0);
    let mut last = 90.0;
    for step in 1..=10 {
        ui.set_time(step as f64 * 0.01);
        let x = x_of(&mut ui);
        assert!(x > last && (x - (90.0 + step as f32 * 10.0)).abs() < 0.5, "step {step}: {x}");
        last = x;
    }
    ui.set_time(0.2);
    assert_eq!(x_of(&mut ui), 190.0);
    // and back
    ui.toggle_class(b, "away").unwrap();
    ui.update(400.0, 300.0);
    ui.set_time(0.25);
    assert!((x_of(&mut ui) - 140.0).abs() < 1.0);
    ui.set_time(0.5);
    assert_eq!(x_of(&mut ui), 90.0);
    // a scale: the box and the corners shrink around the middle
    ui.toggle_class(b, "small").unwrap();
    ui.update(400.0, 300.0);
    ui.set_time(1.0);
    let shape = glasses(&mut ui).0[0].shapes[1];
    assert_eq!((shape.rect, shape.radii), (Rect::new(105.0, 45.0, 30.0, 30.0), [15.0; 4]));
}

#[test]
fn the_light_and_the_highlight_animate() {
    let css = ".panel { material: liquid-glass; glass-light-angle: 0deg; glass-highlight: 0.4; transition: glass-light-angle 100ms linear, glass-highlight 100ms linear } \
               .panel.lit { glass-light-angle: 90deg; glass-highlight: 1 }";
    let mut ui = ui_with(css, PANEL);
    let panel = ui.find("panel").unwrap();
    ui.toggle_class(panel, "lit").unwrap();
    ui.update(400.0, 300.0);
    ui.set_time(0.05);
    let g = glasses(&mut ui).0.remove(0);
    assert!((g.light - 45.0).abs() < 1.0 && (g.highlight - 0.7).abs() < 0.02, "{} {}", g.light, g.highlight);
    ui.set_time(0.2);
    let g = glasses(&mut ui).0.remove(0);
    assert_eq!((g.light, g.highlight), (90.0, 1.0));
    // the light rises, and the glass gets thicker
    let css = ".panel { material: liquid-glass; glass-light-elevation: 20deg; glass-thickness: 4px; transition: glass-light-elevation 100ms linear, glass-thickness 100ms linear } \
               .panel.lit { glass-light-elevation: 80deg; glass-thickness: 12px }";
    let mut ui = ui_with(css, PANEL);
    let panel = ui.find("panel").unwrap();
    ui.toggle_class(panel, "lit").unwrap();
    ui.update(400.0, 300.0);
    ui.set_time(0.05);
    let g = glasses(&mut ui).0.remove(0);
    assert!((g.elevation - 50.0).abs() < 1.0 && (g.thickness.unwrap() - 8.0).abs() < 0.2, "{} {:?}", g.elevation, g.thickness);
    ui.set_time(0.2);
    let g = glasses(&mut ui).0.remove(0);
    assert_eq!((g.elevation, g.thickness), (80.0, Some(12.0)));
    // an animation turns the light
    let css = "@keyframes turn { from { glass-light-angle: 0deg } to { glass-light-angle: 360deg } } .panel { material: liquid-glass; animation: turn 1s linear infinite }";
    let mut ui = ui_with(css, PANEL);
    ui.set_time(0.25);
    let g = glasses(&mut ui).0.remove(0);
    assert!((g.light - 90.0).abs() < 2.0, "{}", g.light);
}

#[test]
fn larger_glass_blurs_more_softly_and_has_a_deeper_shadow() {
    let page = r#"<box id="page" style="width: 400; height: 300; background-color: #204060">
           <box id="small" class="g" style="width: 80; height: 32"/>
           <box id="large" class="g" style="width: 300; height: 200"/>
         </box>"#;
    let css = ".g { material: liquid-glass; backdrop-filter: blur(10px); box-shadow: 0 4px 10px #00000080; border-radius: 16 }";
    let mut ui = ui_with(css, page);
    let (found, _) = glasses(&mut ui);
    let blur = |g: &Glass| match g.filter[..] {
        [FilterOp::Blur(sigma)] => sigma,
        _ => panic!("{:?}", g.filter),
    };
    // a 32 px bar: 8 px thick; a 200 px panel: 24 px. The blur follows the depth
    let (small, large) = (blur(&found[0]), blur(&found[1]));
    assert!((small - 10.0 * rf_render::glass::depth(8.0)).abs() < 1e-4 && (large - 10.0 * rf_render::glass::depth(24.0)).abs() < 1e-4, "{small} {large}");
    assert!(small < 10.0 && large > 13.0, "{small} {large}");
    assert_eq!((found[0].edge, found[0].thickness), (None, None), "auto: the renderer derives them");
    // the shadow of each box: deeper (further down, softer) for the large one
    let tops = [ui.layout(ui.find("small").unwrap()).unwrap().rect.y, ui.layout(ui.find("large").unwrap()).unwrap().rect.y];
    let flat = ui.display_list().flatten();
    let shadows: Vec<(f32, f32)> = flat.cmds.iter().filter_map(|c| if let Cmd::BoxShadow(s) = c { Some((s.rect.y, s.blur)) } else { None }).collect();
    assert_eq!(shadows.len(), 2, "{shadows:?}");
    let shadows = [(shadows[0].0 - tops[0], shadows[0].1), (shadows[1].0 - tops[1], shadows[1].1)];
    assert!(shadows[0].0 < 4.0 && shadows[1].0 > 5.0 && shadows[1].1 > shadows[0].1, "{shadows:?}");
    // glass-depth: 1 keeps the blur and the shadow as written; explicit values win
    let mut ui = ui_with(&format!("{css} .g {{ glass-depth: 1; glass-edge: 6px; glass-thickness: 5px }}"), page);
    let (found, _) = glasses(&mut ui);
    assert_eq!((blur(&found[0]), blur(&found[1]), found[1].edge, found[1].thickness), (10.0, 10.0, Some(6.0), Some(5.0)));
    let flat = ui.display_list().flatten();
    assert!(flat.cmds.iter().all(|c| !matches!(c, Cmd::BoxShadow(s) if s.blur != 10.0)));
}

const FLIPS: &str = r#"<box id="page" style="width: 400; height: 300; background-color: #808080">
       <box id="button" class="g" style="width: 80; height: 32"><text id="label" text="Go"/></box>
       <box id="sidebar" class="g" style="width: 200; height: 240"><text id="row" text="Row"/></box>
     </box>"#;
const FLIP_CSS: &str = ".g { material: liquid-glass; border-radius: 16; color: #101010; box-shadow: 0 4px 12px #00000040 } .g:glass-dark { color: #f0f0f0 }";

fn measured(ui: &mut Ui, button: f32, sidebar: f32) {
    let (b, s) = (ui.find("button").unwrap().0, ui.find("sidebar").unwrap().0);
    ui.set_glass_stats(&[rf_render::GlassStats { key: b, luminance: button, contrast: 0.0, spill: [0.0; 4] }, rf_render::GlassStats { key: s, luminance: sidebar, contrast: 0.0, spill: [0.0; 4] }]);
    ui.update(400.0, 300.0);
}

fn dark(ui: &Ui, id: &str) -> bool {
    ui.context().get_set(ui.find(id).unwrap(), rf_core::atoms::GLASS_DARK) == Some(&rf_core::Value::Bool(true))
}

#[test]
fn a_small_glass_turns_dark_once_and_a_large_one_never() {
    let mut ui = ui_with(FLIP_CSS, FLIPS);
    let (found, _) = glasses(&mut ui);
    assert!(found.iter().all(|g| g.stats), "both are measured (the shadow is auto)");
    // over white: light, dark text
    measured(&mut ui, 0.95, 0.95);
    assert!(!dark(&ui, "button") && !dark(&ui, "sidebar"));
    // over black: the button turns dark and its text light; the sidebar stays
    let label = ui.find("label").unwrap();
    measured(&mut ui, 0.05, 0.05);
    assert!(dark(&ui, "button") && !dark(&ui, "sidebar"));
    assert_eq!(ui.computed_text(label, "color").as_deref(), Some("rgb(240, 240, 240)"));
    assert_eq!(ui.computed_text(ui.find("row").unwrap(), "color").as_deref(), Some("rgb(16, 16, 16)"));
    // the tint moves from light to dark in 150 ms; the sidebar's follows its text
    let tint = |ui: &mut Ui| glasses(ui).0.iter().map(|g| g.tint).collect::<Vec<u32>>();
    assert_eq!(tint(&mut ui), vec![crate::glass::LIGHT_TINT, crate::glass::LIGHT_TINT]);
    ui.set_time(0.075);
    let half = tint(&mut ui)[0];
    assert!(half != crate::glass::LIGHT_TINT && half != crate::glass::DARK_TINT, "{half:08x}");
    assert!(ui.is_animating());
    ui.set_time(0.2);
    assert_eq!(tint(&mut ui), vec![crate::glass::DARK_TINT, crate::glass::LIGHT_TINT]);
    // settled: no more frames
    ui.update(400.0, 300.0);
    assert!(!ui.is_animating());
    // over the edge of a light and a dark part (0.45 to 0.55): no flicker
    for (i, l) in [0.48, 0.52, 0.46, 0.54, 0.5, 0.53, 0.47].into_iter().enumerate() {
        ui.set_time(0.3 + i as f64 * 0.016);
        measured(&mut ui, l, l);
        assert!(dark(&ui, "button"), "{l}");
    }
    // light again only over 0.55
    measured(&mut ui, 0.6, 0.6);
    assert!(!dark(&ui, "button"));
    for l in [0.52, 0.46, 0.5] {
        measured(&mut ui, l, l);
        assert!(!dark(&ui, "button"), "{l}");
    }
    // a set tint does not flip
    let mut ui = ui_with(&format!("{FLIP_CSS} .g {{ glass-tint: #ffffff40 }}"), FLIPS);
    measured(&mut ui, 0.05, 0.05);
    assert!(!dark(&ui, "button"));
}

/// The first frame of a glass already looks as it settles: before any
/// renderer measured its backdrop, `prepare_frame` guesses the numbers
/// from the display list. A small glass over a dark page is dark (its
/// tint, `:glass-dark` and its light text) in that frame, and its shadow
/// follows the backdrop; the frames after it draw the same picture. (It
/// was drawn light, with dark text, until the numbers came back.)
#[test]
fn the_first_frame_shows_the_glass_as_it_settles() {
    for (back, dark_glass) in [("#101418", true), ("#f4f4f4", false)] {
        let page = format!(r#"<box id="page" style="width: 400; height: 300; background-color: {back}"><box id="button" class="g" style="width: 80; height: 32"><text id="label" text="Go"/></box></box>"#);
        // (the text's colour has a transition: in the first frame it does
        // not fade from the colour it has on light glass)
        let css = format!("{FLIP_CSS} .g {{ transition: color 200ms }}");
        let mut ui = ui_with(&css, &page);
        let flat = ui.prepare_frame(400.0, 300.0).0.flatten();
        let glass: Vec<&Glass> = flat.cmds.iter().filter_map(|c| if let Cmd::Glass(g) = c { Some(&**g) } else { None }).collect();
        assert_eq!(glass.len(), 1);
        let tint = if dark_glass { crate::glass::DARK_TINT } else { crate::glass::LIGHT_TINT };
        assert_eq!(glass[0].tint, tint, "{back}: the tint of the first frame");
        assert_eq!(dark(&ui, "button"), dark_glass, "{back}: :glass-dark in the first frame");
        let text = if dark_glass { "rgb(240, 240, 240)" } else { "rgb(16, 16, 16)" };
        assert_eq!(ui.computed_text(ui.find("label").unwrap(), "color").as_deref(), Some(text), "{back}: the text in the first frame");
        assert!(!ui.is_animating(), "{back}: nothing moves");
        let shadow = flat.cmds.iter().find_map(|c| if let Cmd::BoxShadow(s) = c { Some(s.color >> 24) } else { None }).unwrap();
        assert_ne!(shadow, 0x40, "{back}: the shadow follows the backdrop in the first frame");
        // on the CPU: the first picture is the one the glass settles at
        let mut ui = ui_with(&css, &page);
        let mut target = rf_render::Surface::new(400, 300);
        ui.render_into(&mut target, 1.0);
        let first: Vec<u32> = (0..300).flat_map(|y| (0..400).map(move |x| (x, y))).map(|(x, y)| target.pixel(x, y)).collect();
        for i in 0..30 {
            ui.set_time(0.02 * (i + 1) as f64);
            if ui.needs_render(400.0, 300.0) {
                ui.render_into(&mut target, 1.0);
            }
        }
        assert!(!ui.is_animating());
        let differ = (0..300).flat_map(|y| (0..400).map(move |x| (x, y))).zip(&first).filter(|&((x, y), p)| *p != target.pixel(x, y)).count();
        assert_eq!(differ, 0, "{back}: the first frame and the settled one differ in {differ} pixels");
    }
}

#[test]
fn the_shadow_is_stronger_over_text_than_over_a_plain_light_page() {
    use crate::glass::shadow_factor;
    // text behind the blur: the luminance varies
    let (text, white, plain_dark) = (shadow_factor(0.8, 0.1), shadow_factor(0.97, 0.0), shadow_factor(0.2, 0.0));
    assert!(text > 1.0 && white < 0.5 && plain_dark > white && text > plain_dark, "{text} {white} {plain_dark}");
    let alpha = |ui: &mut Ui| {
        ui.update(400.0, 300.0);
        let flat = ui.display_list().flatten();
        flat.cmds.iter().filter_map(|c| if let Cmd::BoxShadow(s) = c { Some(s.color >> 24) } else { None }).collect::<Vec<u32>>()
    };
    let mut ui = ui_with(FLIP_CSS, FLIPS);
    assert_eq!(alpha(&mut ui), vec![0x40, 0x40], "as written before any numbers");
    let b = ui.find("button").unwrap().0;
    ui.set_glass_stats(&[rf_render::GlassStats { key: b, luminance: 0.8, contrast: 0.1, spill: [0.0; 4] }]);
    let over_text = alpha(&mut ui)[0];
    let mut ui = ui_with(FLIP_CSS, FLIPS);
    ui.set_glass_stats(&[rf_render::GlassStats { key: b, luminance: 0.97, contrast: 0.0, spill: [0.0; 4] }]);
    let over_white = alpha(&mut ui)[0];
    assert!(over_text > 0x40 && over_white < 0x40, "{over_text:x} {over_white:x}");
    // glass-shadow: none keeps it as written
    let mut ui = ui_with(&format!("{FLIP_CSS} .g {{ glass-shadow: none; glass-tint: #ffffff40 }}"), FLIPS);
    ui.set_glass_stats(&[rf_render::GlassStats { key: b, luminance: 0.8, contrast: 0.1, spill: [0.0; 4] }]);
    assert_eq!(alpha(&mut ui)[0], 0x40);
    assert!(!glasses(&mut ui).0[0].stats, "nothing to measure");
}

#[test]
fn the_cpu_renderer_measures_the_backdrop_and_the_glass_follows() {
    // a button over the white half of the page, then over the black half
    let page = |left: f32| {
        format!(
            r#"<box id="page" style="width: 400; height: 300">
                 <box style="position: absolute; left: 0; top: 0; width: 200; height: 300; background-color: #ffffff"/>
                 <box style="position: absolute; left: 200; top: 0; width: 200; height: 300; background-color: #000000"/>
                 <box id="button" class="g" style="position: absolute; left: {left}; top: 100; width: 60; height: 32"/>
               </box>"#
        )
    };
    let css = ".g { material: liquid-glass; border-radius: 16; backdrop-filter: blur(4px); glass-shadow: none }";
    let mut ui = ui_with(css, &page(40.0));
    let mut target = rf_render::Surface::new(400, 300);
    ui.render_into(&mut target, 1.0);
    let id = ui.find("button").unwrap();
    let look = |ui: &Ui| ui.frame.glass_looks.get(&id).copied().expect("measured");
    assert!(look(&ui).luminance > 0.9 && look(&ui).contrast < 0.01 && !look(&ui).dark, "{:?}", look(&ui));
    // moved over black: dark after the next frame, then nothing more to do
    let left = ui.find("button").unwrap();
    ui.set_style(left, "position: absolute; left: 300; top: 100; width: 60; height: 32").unwrap();
    ui.render_into(&mut target, 1.0);
    assert!(look(&ui).luminance < 0.1 && look(&ui).dark, "{:?}", look(&ui));
    let mut frames = 0;
    for i in 0..40 {
        ui.set_time(0.02 * (i + 1) as f64);
        if ui.needs_render(400.0, 300.0) {
            ui.render_into(&mut target, 1.0);
            frames += 1;
        }
    }
    assert!(frames > 0 && frames < 15, "the tint eased in {frames} frames, then stopped");
    assert!(!ui.is_animating() && !ui.needs_render(400.0, 300.0));
    // on the edge of both: the middle of the two, and it stays dark
    ui.set_style(left, "position: absolute; left: 170; top: 100; width: 60; height: 32").unwrap();
    ui.render_into(&mut target, 1.0);
    assert!((0.35..0.65).contains(&look(&ui).luminance) && look(&ui).dark, "{:?}", look(&ui));
}

// ---- the glow of a touch ----------------------------------------------------------

const GLOW_CSS: &str = ".row { position: absolute; left: 20; top: 20; flex-direction: row; gap: 8 }
     .g { width: 100; height: 40; border-radius: 20; material: liquid-glass; glass-shadow: none; glass-tint: #ffffff40; transition: glass-glow 200ms linear }
     .g:active { glass-glow: 1 }
     .far { margin-left: 40 }
     .group { position: absolute; left: 20; top: 150; flex-direction: row; gap: 4; glass-merge: 12px }";

/// Three glass buttons in a row (a and b 8px apart, c 48px further) and a
/// glass group of two below.
const GLOWS: &str = r#"<box id="page" style="width: 400; height: 300; background-color: #204060">
       <box class="row"><box id="a" class="g"/><box id="b" class="g"/><box id="c" class="g far"/></box>
       <box class="group"><box id="m1" class="g"/><box id="m2" class="g"/></box>
     </box>"#;

/// The glows of a, b, c and the group at the time `t`.
fn glows_at(ui: &mut Ui, t: f64) -> Vec<Option<rf_render::GlassGlow>> {
    ui.set_time(t);
    let (found, _) = glasses(ui);
    assert_eq!(found.len(), 4);
    found.iter().map(|g| g.glow).collect()
}

fn press_at(ui: &mut Ui, x: f32, y: f32) {
    use crate::{Input, Modifiers, PointerButton};
    ui.input(Input::PointerMove { x, y });
    ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
}

fn release_at(ui: &mut Ui, x: f32, y: f32) {
    use crate::{Input, PointerButton};
    ui.input(Input::PointerUp { x, y, button: PointerButton::Primary });
}

/// How much light the glow `g` gives at the point `q` (rf-render's
/// definition, the one the shaders follow).
fn light(g: &rf_render::GlassGlow, q: [f32; 2]) -> f32 {
    rf_render::glass::glow([g.at[0], g.at[1], g.radius, g.strength], q)
}

#[test]
fn a_press_makes_the_glass_glow_from_under_the_finger_and_onto_its_neighbour() {
    let mut ui = ui_with(GLOW_CSS, GLOWS);
    assert_eq!(glows_at(&mut ui, 0.0), vec![None; 4], "no glow at rest");
    // a press 10px inside the left end of a
    press_at(&mut ui, 30.0, 40.0);
    assert_eq!(glows_at(&mut ui, 0.0), vec![None; 4], "the strength starts at 0");
    let mut last_radius = 0.0;
    for (i, t) in [0.05, 0.1, 0.2, 0.3, 0.4].into_iter().enumerate() {
        let g = glows_at(&mut ui, t);
        let a = g[0].expect("a glows");
        assert_eq!(a.at, [30.0, 40.0], "under the finger");
        assert!(a.radius > last_radius || t > 0.3, "it grows for 300ms: {t} {}", a.radius);
        last_radius = a.radius;
        assert!((a.strength - (t as f32 / 0.2).min(1.0)).abs() < 0.01, "{t}: {}", a.strength);
        // strongest under the finger, less toward the far end of a
        assert!(light(&a, [30.0, 40.0]) > light(&a, [70.0, 40.0]) && light(&a, [70.0, 40.0]) > light(&a, [115.0, 40.0]), "{a:?}");
        // b, 8px away, gets a part of it from the same point; c, far, none
        let b = g[1].expect("b glows too");
        assert!(b.at == a.at && b.radius == a.radius && b.strength < a.strength * 0.5, "{b:?}");
        assert_eq!((g[2], g[3]), (None, None));
        if i == 0 {
            assert!(light(&b, [130.0, 40.0]) == 0.0, "at first it is small: {b:?}");
        }
    }
    // full grown it reaches past a's right end into b
    let g = glows_at(&mut ui, 0.5);
    let (a, b) = (g[0].unwrap(), g[1].unwrap());
    assert!((a.radius - 1.5 * 90f32.hypot(20.0)).abs() < 0.01, "{a:?}");
    assert!(light(&b, [130.0, 40.0]) > 0.0);
    // the button goes up: the glow fades in 200ms and goes
    release_at(&mut ui, 30.0, 40.0);
    glows_at(&mut ui, 0.5);
    let fading = glows_at(&mut ui, 0.6)[0].unwrap();
    assert!((fading.strength - 0.5).abs() < 0.01 && fading.at == [30.0, 40.0], "{fading:?}");
    assert_eq!(glows_at(&mut ui, 0.75), vec![None; 4]);
    assert!(ui.frame.glows.borrow().is_empty());
    // then nothing more to draw
    let mut target = rf_render::Surface::new(400, 300);
    ui.render_into(&mut target, 1.0);
    let mut frames = 0;
    for i in 1..20 {
        ui.set_time(0.75 + 0.02 * i as f64);
        if ui.needs_render(400.0, 300.0) {
            frames += 1;
            ui.render_into(&mut target, 1.0);
        }
    }
    assert!(frames == 0 && !ui.is_animating(), "{frames}");
}

#[test]
fn the_glow_of_a_shape_in_a_glass_group_reaches_the_other_shapes() {
    let mut ui = ui_with(GLOW_CSS, GLOWS);
    glows_at(&mut ui, 0.0);
    press_at(&mut ui, 40.0, 170.0);
    glows_at(&mut ui, 0.0);
    glows_at(&mut ui, 0.05);
    let g = glows_at(&mut ui, 0.5);
    assert_eq!((g[0], g[1], g[2]), (None, None, None));
    let group = g[3].expect("the group glows");
    assert_eq!((group.at, group.strength), ([40.0, 170.0], 1.0));
    // m2 starts at x 124: the glow is there, weaker than under the finger
    assert!(light(&group, [130.0, 170.0]) > 0.05 && light(&group, [130.0, 170.0]) < light(&group, [40.0, 170.0]), "{group:?}");
}

#[test]
fn with_reduced_motion_the_glow_does_not_grow_nor_spread() {
    let mut ui = ui_with(GLOW_CSS, GLOWS);
    ui.set_reduced_motion(true);
    glows_at(&mut ui, 0.0);
    press_at(&mut ui, 30.0, 40.0);
    glows_at(&mut ui, 0.0);
    let g = glows_at(&mut ui, 0.05);
    let a = g[0].expect("a glows");
    // at its full size at once, and it ends at a's far corner
    assert!((a.radius - 90f32.hypot(20.0)).abs() < 0.01, "{a:?}");
    assert_eq!(g[1], None, "no spread to b");
    // when the strength is full, nothing moves
    glows_at(&mut ui, 0.25);
    let mut target = rf_render::Surface::new(400, 300);
    ui.render_into(&mut target, 1.0);
    ui.set_time(0.3);
    assert!(!ui.is_animating() && !ui.needs_render(400.0, 300.0));
}

// ---- glass that comes and goes ----------------------------------------------------

/// The presence of each glass of the next frame, and the alpha of each
/// box-shadow.
fn presences(ui: &mut Ui) -> (Vec<f32>, Vec<u32>) {
    ui.update(400.0, 300.0);
    let flat = ui.display_list().flatten();
    let glass = flat.cmds.iter().filter_map(|c| if let Cmd::Glass(g) = c { Some(g.presence) } else { None }).collect();
    let shadows = flat.cmds.iter().filter_map(|c| if let Cmd::BoxShadow(s) = c { Some(s.color >> 24) } else { None }).collect();
    (glass, shadows)
}

#[test]
fn glass_presence_scales_the_glass_and_its_shadow_and_0_draws_none() {
    let css = |p: &str| format!(".panel {{ material: liquid-glass; glass-shadow: none; box-shadow: 0 4px 12px #00000080; glass-presence: {p} }}");
    let mut ui = ui_with(&css("1"), PANEL);
    assert_eq!(presences(&mut ui), (vec![1.0], vec![0x80]));
    let mut ui = ui_with(&css("0.5"), PANEL);
    assert_eq!(presences(&mut ui), (vec![0.5], vec![0x40]));
    let mut ui = ui_with(&css("0"), PANEL);
    let (glass, shadows) = presences(&mut ui);
    assert!(glass.is_empty() && shadows.iter().all(|&a| a == 0), "{glass:?} {shadows:?}");
    // a group that is not there draws nothing either
    let group = ".row { glass-merge: 8px } .g { material: liquid-glass; width: 40; height: 40; glass-presence: 0 }";
    let mut ui = ui_with(group, r#"<box class="row"><box class="g"/><box class="g"/></box>"#);
    assert!(presences(&mut ui).0.is_empty());
}

#[test]
fn a_glass_materializes_with_starting_style_and_goes_with_a_class() {
    let css = ".panel { material: liquid-glass; backdrop-filter: blur(8px); glass-shadow: none; transition: glass-presence 200ms linear }
               @starting-style { .panel { glass-presence: 0 } }
               .panel.closing { glass-presence: 0 }";
    let mut ui = ui_with(css, r#"<box id="page" style="width: 400; height: 300; background-color: #204060"/>"#);
    let page = ui.find("page").unwrap();
    let panel = ui.load_markup(r#"<box id="panel" class="panel" style="width: 200; height: 100"/>"#).unwrap();
    ui.append_child(page, panel).unwrap();
    // it comes: from nothing, in steps that only grow
    let mut seen = Vec::new();
    for i in 0..=12 {
        ui.set_time(i as f64 * 0.02);
        seen.push(presences(&mut ui).0.first().copied().unwrap_or(0.0));
    }
    assert!(seen[0] == 0.0 && seen.windows(2).all(|w| w[1] >= w[0]) && seen[5] > 0.3 && seen[5] < 0.7 && seen[12] == 1.0, "{seen:?}");
    // the filter of the glass is the same in every frame: its backdrop is not filtered again
    // (the presence mixes the plain and the filtered backdrop: rf-render)
    // it goes: back to nothing, and no glass is drawn
    ui.add_class(panel, "closing").unwrap();
    let mut gone = Vec::new();
    for i in 0..=12 {
        ui.set_time(1.0 + i as f64 * 0.02);
        gone.push(presences(&mut ui).0.first().copied().unwrap_or(0.0));
    }
    assert!(gone.windows(2).all(|w| w[1] <= w[0]) && gone[12] == 0.0, "{gone:?}");
    assert!(presences(&mut ui).0.is_empty());
}

// ---- color spill ------------------------------------------------------------------

/// A sidebar of glass (160 x 260) next to a red block, and a small glass
/// button (60 x 32) next to another red block, both with a shadow.
const SPILL: &str = r#"<box id="page" style="width: 400; height: 300; background-color: #ffffff">
       <box style="position: absolute; left: 0; top: 20; width: 30; height: 260; background-color: #ff0000"/>
       <box id="side" class="g" style="position: absolute; left: 40; top: 20; width: 160; height: 260"/>
       <box style="position: absolute; left: 240; top: 100; width: 30; height: 32; background-color: #ff0000"/>
       <box id="button" class="g" style="position: absolute; left: 280; top: 100; width: 60; height: 32"/>
     </box>"#;

#[test]
fn the_color_next_to_a_large_glass_spills_onto_its_rim_and_shadow() {
    let css = ".g { material: liquid-glass; border-radius: 16; backdrop-filter: blur(4px); glass-tint: #ffffff40; box-shadow: 0 4px 12px #00000080 }";
    let shadows = |ui: &mut Ui| {
        ui.update(400.0, 300.0);
        let flat = ui.display_list().flatten();
        flat.cmds.iter().filter_map(|c| if let Cmd::BoxShadow(s) = c { Some(s.color) } else { None }).collect::<Vec<u32>>()
    };
    let mut ui = ui_with(css, SPILL);
    // auto: the sidebar spills, the small button does not
    let (g, _) = glasses(&mut ui);
    assert_eq!(g.len(), 2);
    assert!(g[0].spill.is_none() && g[0].spill_amount() == rf_render::glass::SPILL_AUTO && g[0].reach() > 0.0, "{:?}", g[0].spill);
    assert_eq!(g[1].spill_amount(), 0.0);
    // before any numbers the shadows are black, as written
    let black = shadows(&mut ui);
    assert!(black.iter().all(|c| c & 0x00FF_FFFF == 0), "{black:x?}");
    // the CPU renderer measures the colour around the sidebar: its shadow
    // turns red; the button's shadow stays black
    let mut target = rf_render::Surface::new(400, 300);
    ui.render_into(&mut target, 1.0);
    let side = ui.find("side").unwrap();
    let look = ui.frame.glass_looks.get(&side).copied().expect("the sidebar is measured");
    assert!(look.spill[0] > 0.9 && look.spill[1] < 0.1 && look.spill[3] > 0.1, "{:?}", look.spill);
    let tinted = shadows(&mut ui);
    let ch = |c: u32, shift: u32| (c >> shift) & 0xFF;
    assert!(ch(tinted[0], 16) > 10 && ch(tinted[0], 8) == 0 && ch(tinted[0], 0) == 0, "the sidebar's shadow: {:x}", tinted[0]);
    assert_eq!(tinted[1] & 0x00FF_FFFF, 0, "the button's shadow");
    // the pixels: the sidebar's rim next to the red block is red, its far
    // rim is not
    let px = |x: u32, y: u32| target.pixel(x, y);
    let (near, far) = (px(45, 150), px(195, 150));
    assert!(ch(near, 16) > ch(near, 8) + 20, "near the red block: {near:x}");
    assert!(ch(far, 16) < ch(far, 8) + 8, "the far rim: {far:x}");
    // the button's rim next to its red block is as without a spill
    let mut plain = ui_with(&format!("{css} #button {{ glass-spill: 0 }}"), SPILL);
    let mut other = rf_render::Surface::new(400, 300);
    plain.render_into(&mut other, 1.0);
    assert_eq!(target.pixel(281, 116), other.pixel(281, 116));
    // glass-spill: 0 turns it off for the sidebar too
    let mut off = ui_with(&format!("{css} #side {{ glass-spill: 0 }}"), SPILL);
    off.render_into(&mut other, 1.0);
    let flat = shadows(&mut off);
    assert_eq!(flat[0] & 0x00FF_FFFF, 0);
    let rim = other.pixel(45, 150);
    assert!(ch(rim, 16) < ch(rim, 8) + 8, "no spill: {rim:x}");
}
