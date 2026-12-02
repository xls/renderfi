//! Effect layers on the UI side (layers.rs): which nodes get a layer, the
//! kept pictures, the CSS effects in the display list, hit testing of
//! `clip-path`, and transitions of filters and shapes.

use crate::{Input, Ui};
use rf_core::NodeId;
use rf_core::effects::{ClipPath, FilterFn};
use rf_render::{BlendMode, Cmd, DisplayList, FilterOp, Layer};
use std::sync::Arc;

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

fn layers(list: &DisplayList) -> Vec<&Layer> {
    list.cmds.iter().filter_map(|c| if let Cmd::PushLayer(l) = c { Some(&**l) } else { None }).collect()
}

/// The chunk (the nested list) of the first layer in the list.
fn chunk(list: &DisplayList) -> Arc<DisplayList> {
    let at = list.cmds.iter().position(|c| matches!(c, Cmd::PushLayer(_))).expect("a layer");
    match &list.cmds[at + 1] {
        Cmd::List { list, .. } => list.clone(),
        other => panic!("a layer holds its chunk as a list, not {other:?}"),
    }
}

fn frame(ui: &mut Ui) -> DisplayList {
    ui.update(400.0, 300.0);
    ui.display_list().clone()
}

const PANEL: &str = r#"<box id="page" style="width: 400; height: 300; background-color: #ffffff">
       <box id="panel" class="panel" style="width: 200; height: 100; background-color: #ff0000">
         <box id="a" style="width: 50; height: 50; background-color: #0000ff"/>
         <text id="t" text="label"/>
       </box>
     </box>"#;

#[test]
fn opacity_makes_a_layer_only_for_more_than_one_child() {
    // a leaf: its colours fade, no layer
    let mut ui = ui_with("", r#"<box style="width: 400; height: 300"><box id="leaf" style="width: 50; height: 50; background-color: #ff0000; opacity: 0.5"/></box>"#);
    let list = frame(&mut ui);
    assert!(layers(&list).is_empty(), "a single leaf keeps the cheap path");
    assert!(list.cmds.iter().any(|c| matches!(c, Cmd::Rect { fill: rf_render::Fill::Solid(0x80FF_0000), .. })), "{:?}", list.cmds);

    // a background and children: one picture that fades as a whole
    let mut ui = ui_with(".panel { opacity: 0.5 }", PANEL);
    let list = frame(&mut ui);
    let found = layers(&list);
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].opacity, found[0].blend, found[0].filter.is_none(), found[0].mask.is_none()), (0.5, BlendMode::Normal, true, true));
    assert!(found[0].cache.is_some());
    // inside the layer the colours are not faded
    let inside = chunk(&list);
    assert!(inside.cmds.iter().any(|c| matches!(c, Cmd::Rect { fill: rf_render::Fill::Solid(0xFFFF_0000), .. })), "{:?}", inside.cmds);
    assert!(inside.cmds.iter().any(|c| matches!(c, Cmd::Glyphs { .. })));
    // the layer covers the panel
    let b = found[0].bounds;
    assert!(b.x <= 0.0 && b.y <= 0.0 && b.x + b.width >= 200.0 && b.y + b.height >= 100.0, "{b:?}");

    // one child: no layer, the opacity goes on to the child's colours
    let one = r#"<box style="width: 400; height: 300">
         <box style="width: 80; height: 80; background-color: #ff0000; opacity: 0.5"><box style="width: 20; height: 20; background-color: #0000ff; opacity: 0.5"/></box>
       </box>"#;
    let mut ui = ui_with("", one);
    let list = frame(&mut ui);
    assert!(layers(&list).is_empty(), "one child keeps the cheap path");
    let fills: Vec<u32> = list.cmds.iter().filter_map(|c| if let Cmd::Rect { fill: rf_render::Fill::Solid(c), .. } = c { Some(*c) } else { None }).collect();
    assert_eq!(fills, [0x80FF_0000, 0x4000_00FF]);

    // opacity 1 and no effect: no layer
    let mut ui = ui_with("", PANEL);
    assert!(layers(&frame(&mut ui)).is_empty());
}

#[test]
fn group_opacity_fades_overlapping_children_as_one_picture() {
    // a blue box over the red panel, both at 50% on white: where they
    // overlap only blue shows through, never red under blue
    let mut ui = ui_with(".panel { opacity: 0.5 }", PANEL);
    let s = ui.render(400, 300, 1.0);
    let over = s.pixel(20, 20);
    let beside = s.pixel(150, 80);
    let rgb = |c: u32| ((c >> 16) & 0xFF, (c >> 8) & 0xFF, c & 0xFF);
    let near = |a: (u32, u32, u32), b: (u32, u32, u32)| a.0.abs_diff(b.0) <= 2 && a.1.abs_diff(b.1) <= 2 && a.2.abs_diff(b.2) <= 2;
    assert!(near(rgb(over), (128, 128, 255)), "blue at 50% on white, {over:08x}");
    assert!(near(rgb(beside), (255, 128, 128)), "red at 50% on white, {beside:08x}");
}

#[test]
fn filter_blend_mask_and_will_change_make_layers() {
    for (css, check) in [
        (".panel { filter: blur(4px) saturate(1.5) brightness(0.9) }", (|l: &Layer| {
            let f = l.filter.as_ref().expect("a filter");
            // the two colour functions are one matrix
            f.len() == 2 && matches!(f[0], FilterOp::Blur(s) if s == 4.0) && matches!(f[1], FilterOp::Color(_))
        }) as fn(&Layer) -> bool),
        (".panel { mix-blend-mode: multiply }", |l| l.blend == BlendMode::Multiply),
        (".panel { mask-image: linear-gradient(to right, #000, transparent) }", |l| l.mask.is_some()),
        (".panel { mask-image: radial-gradient(circle at 50% 50%, #000 0%, #0000 100%) }", |l| l.mask.is_some()),
        (".panel { clip-path: ellipse(50% 50% at 50% 50%) }", |l| l.mask.is_some()),
        (".panel { clip-path: polygon(0 0, 100% 0, 50% 100%) }", |l| l.mask.is_some()),
        (".panel { will-change: opacity }", |l| l.opacity == 1.0 && l.filter.is_none() && l.mask.is_none() && l.cache.is_some()),
    ] {
        let mut ui = ui_with(css, PANEL);
        let list = frame(&mut ui);
        let found = layers(&list);
        assert_eq!(found.len(), 1, "{css}");
        assert!(check(found[0]), "{css}: {:?}", found[0]);
        assert!(ui.take_warnings().is_empty(), "{css}");
    }
}

#[test]
fn inset_and_circle_clip_paths_are_rounded_clips_and_backdrop_is_one_command() {
    let mut ui = ui_with(".panel { clip-path: inset(10px 20px round 8px) }", PANEL);
    let list = frame(&mut ui);
    assert!(layers(&list).is_empty(), "no layer for inset()");
    assert!(list.cmds.iter().any(|c| matches!(c, Cmd::PushClip { rect, radius } if *radius == 8.0 && (rect.x, rect.y, rect.width, rect.height) == (20.0, 10.0, 160.0, 80.0))), "{:?}", list.cmds);
    let (push, pop) = (list.cmds.iter().filter(|c| matches!(c, Cmd::PushClip { .. })).count(), list.cmds.iter().filter(|c| matches!(c, Cmd::PopClip)).count());
    assert_eq!(push, pop);

    let mut ui = ui_with(".panel { clip-path: circle(40px at 50px 50px) }", PANEL);
    let list = frame(&mut ui);
    assert!(layers(&list).is_empty(), "no layer for circle()");
    assert!(list.cmds.iter().any(|c| matches!(c, Cmd::PushClip { rect, radius } if *radius == 40.0 && (rect.x, rect.y, rect.width, rect.height) == (10.0, 10.0, 80.0, 80.0))));

    // backdrop-filter: the command comes before the node's own background
    let mut ui = ui_with(".panel { backdrop-filter: blur(12px) saturate(1.8); background-color: #ffffff40; border-radius: 10 }", PANEL);
    let list = frame(&mut ui);
    assert!(layers(&list).is_empty(), "no layer for backdrop-filter");
    let at = list.cmds.iter().position(|c| matches!(c, Cmd::Backdrop { .. })).expect("a backdrop command");
    let Cmd::Backdrop { rect, radii, filter, cache } = &list.cmds[at] else { unreachable!() };
    assert_eq!(((rect.width, rect.height), radii.as_uniform(), filter.len()), ((200.0, 100.0), Some(10.0), 2));
    assert_eq!(*cache, Some(ui.find("panel").unwrap().0), "the node is the cache key");
    assert!(matches!(&list.cmds[at + 1], Cmd::Rect { rect, .. } if rect.width == 200.0), "{:?}", list.cmds[at + 1]);
}

#[test]
fn the_kept_picture_is_used_again_while_opacity_animates() {
    let mut ui = ui_with(".panel { opacity: 1; transition: opacity 100ms linear } .panel.dim { opacity: 0.2 }", PANEL);
    let panel = ui.find("panel").unwrap();
    ui.toggle_class(panel, "dim").unwrap();
    ui.update(400.0, 300.0);
    ui.set_time(0.01);
    let first = frame(&mut ui);
    let (kept, version) = (chunk(&first), layers(&first)[0].cache);
    let mut last = layers(&first)[0].opacity;
    for step in 2..9 {
        ui.set_time(step as f64 * 0.01);
        let list = frame(&mut ui);
        let layer = layers(&list)[0].clone();
        assert!(layer.opacity < last, "the fade goes on");
        last = layer.opacity;
        assert!(Arc::ptr_eq(&kept, &chunk(&list)), "step {step}: the picture is not recorded again");
        assert_eq!(layer.cache, version, "step {step}: the same version, so a GPU keeps the texture");
    }
    // a change inside records it again, with a new version
    let a = ui.find("a").unwrap();
    ui.set_style(a, "background-color: #00ff00").unwrap();
    let list = frame(&mut ui);
    assert!(!Arc::ptr_eq(&kept, &chunk(&list)));
    assert_ne!(layers(&list)[0].cache, version);
    assert!(chunk(&list).cmds.iter().any(|c| matches!(c, Cmd::Rect { fill: rf_render::Fill::Solid(0xFF00_FF00), .. })));
}

/// Every kind of change inside a kept layer must record it again.
#[test]
fn changes_inside_a_kept_layer_record_it_again() {
    // (the colour of `a` comes from the sheet here, so :hover can change it)
    let markup = PANEL.replace("; background-color: #0000ff", "");
    let css = ".panel { will-change: transform } #a { background-color: #0000ff } #a:hover { background-color: #00ff00 } .wide { width: 80 }
               @keyframes pulse { from { background-color: #0000ff } to { background-color: #ffff00 } }";
    type Change = fn(&mut Ui, NodeId, NodeId);
    let changes: [(&str, Change); 7] = [
        ("hover colour", |ui, _, _| drop(ui.input(Input::PointerMove { x: 10.0, y: 10.0 }))),
        ("text", |ui, _, t| ui.set(t, "text", "other").unwrap()),
        ("class that changes layout", |ui, a, _| drop(ui.toggle_class(a, "wide"))),
        ("a new child", |ui, a, _| {
            ui.add(Some(a), "box", "width: 5; height: 5; background-color: #000000").unwrap();
        }),
        ("a removed child", |ui, _, t| ui.destroy(t).unwrap()),
        ("an animation of a child", |ui, a, _| ui.set(a, "animation", "pulse 1s linear infinite").unwrap()),
        ("a child's opacity", |ui, a, _| ui.set_style(a, "opacity: 0.5").unwrap()),
    ];
    for (what, change) in changes {
        let mut ui = ui_with(css, &markup);
        let (a, t) = (ui.find("a").unwrap(), ui.find("t").unwrap());
        let before = frame(&mut ui);
        // (nothing changed: the same picture)
        ui.frame.invalidate_style();
        let same = frame(&mut ui);
        assert!(Arc::ptr_eq(&chunk(&before), &chunk(&same)), "{what}: kept while nothing changes");
        change(&mut ui, a, t);
        ui.set_time(0.5);
        let after = frame(&mut ui);
        assert!(!Arc::ptr_eq(&chunk(&before), &chunk(&after)), "{what}: recorded again");
        assert_ne!(layers(&before)[0].cache, layers(&after)[0].cache, "{what}: a new version");
        // and it is what a UI that keeps nothing draws
        let fresh = {
            ui.frame.invalidate();
            frame(&mut ui)
        };
        let strip = |l: &DisplayList| {
            let mut flat = l.flatten();
            flat.cmds.iter_mut().for_each(|c| {
                if let Cmd::PushLayer(layer) = c {
                    layer.cache = None;
                }
            });
            flat
        };
        assert!(strip(&after) == strip(&fresh), "{what}: the same picture as a fresh paint");
    }
}

#[test]
fn scrolling_inside_a_kept_layer_records_it_again_and_moving_the_layer_does_not() {
    let markup = r#"<box id="page" style="width: 400; height: 300">
         <box id="panel" style="will-change: transform; width: 200; height: 100; overflow: scroll">
           <box style="width: 50; height: 500; flex-shrink: 0; background-color: #0000ff"/>
         </box>
       </box>"#;
    let mut ui = ui_with("", markup);
    let panel = ui.find("panel").unwrap();
    let before = frame(&mut ui);
    ui.input(Input::PointerMove { x: 20.0, y: 20.0 });
    ui.input(Input::Wheel { dx: 0.0, dy: 40.0 });
    let after = frame(&mut ui);
    assert!(!Arc::ptr_eq(&chunk(&before), &chunk(&after)), "scrolled content is drawn again");
    // a transform set from code, frame after frame: the same picture
    // (from step 1: with no transform at all the boxes are on the pixel
    // grid and the text is hinted, which is another picture)
    let mut kept = None;
    for step in 1..5 {
        ui.set_time(1.0 + step as f64 * 0.016);
        ui.set_style(panel, &format!("transform: translate({}px, 0) rotate({}deg)", step * 3, step * 2)).unwrap();
        let list = frame(&mut ui);
        let now = chunk(&list);
        if let Some(kept) = &kept {
            assert!(Arc::ptr_eq(kept, &now), "step {step}: a transform does not record the layer again");
        }
        kept = Some(now);
    }
}

#[test]
fn scrolling_above_kept_layers_moves_them_and_keeps_their_pictures() {
    // a blurred box, and a blurred plane in a 3D scene, on a page that scrolls
    let markup = r#"<box id="page" style="width: 400; height: 300; overflow: scroll">
         <box style="width: 300; height: 900; flex-shrink: 0">
           <box style="width: 100; height: 60; filter: blur(3px); background-color: #ff0000"><text text="soft"/></box>
           <box style="width: 200; height: 120; perspective: 500px">
             <box style="width: 200; height: 120; transform-style: preserve-3d; transform: rotateY(20deg)">
               <box style="width: 100; height: 60; filter: blur(2px); transform: translateZ(-50px); background-color: #00ff00"><text text="far"/></box>
             </box>
           </box>
         </box>
       </box>"#;
    let mut ui = ui_with("", markup);
    let page = ui.find("page").unwrap();
    let versions = |l: &DisplayList| layers(&l.flatten()).iter().map(|l| l.cache).collect::<Vec<_>>();
    let strip = |l: &DisplayList| {
        let mut flat = l.flatten();
        flat.cmds.iter_mut().for_each(|c| {
            if let Cmd::PushLayer(layer) = c {
                layer.cache = None;
            }
        });
        flat
    };
    let mut before = versions(&frame(&mut ui));
    assert_eq!(before.len(), 2);
    // (y, the flat layer keeps its picture: whole pixels keep it on the
    // pixel grid, and a scroll offset is painted on the grid: 63.5 as 64)
    for (y, flat_kept) in [(40.0, true), (41.0, true), (63.5, true)] {
        ui.set_scroll_offset(page, 0.0, y);
        let list = frame(&mut ui);
        let now = versions(&list);
        assert_eq!(now[0] == before[0], flat_kept, "scrolled to {y}: the flat layer");
        assert_eq!(now[1], before[1], "scrolled to {y}: the layer in 3D keeps its picture");
        let fresh = {
            ui.frame.invalidate();
            frame(&mut ui)
        };
        assert!(strip(&list) == strip(&fresh), "scrolled to {y}: the same picture as a fresh paint");
        before = versions(&fresh);
    }
    // a fixed node may be inside any layer: then a scroll records them all
    let fixed = markup.replace(r#"<box style="width: 300; height: 900; flex-shrink: 0">"#, r#"<box style="width: 300; height: 900; flex-shrink: 0"><box style="position: fixed; width: 5; height: 5"/>"#);
    let mut ui = ui_with("", &fixed);
    let page = ui.find("page").unwrap();
    let first = versions(&frame(&mut ui));
    ui.set_scroll_offset(page, 0.0, 40.0);
    let now = versions(&frame(&mut ui));
    assert!(now.iter().zip(&first).all(|(a, b)| a != b), "{first:?} -> {now:?}");
}

/// The page (the root as the viewport) scrolls like a scroll container:
/// the layers in it move and keep their pictures.
#[test]
fn scrolling_the_page_keeps_the_layer_pictures() {
    let markup = r#"<box id="page" style="width: 400; height: 300">
         <box style="width: 300; height: 900; flex-shrink: 0">
           <box style="width: 100; height: 60; filter: blur(3px); background-color: #ff0000"><text text="soft"/></box>
           <box style="width: 200; height: 120; perspective: 500px">
             <box style="width: 200; height: 120; transform-style: preserve-3d; transform: rotateY(20deg)">
               <box style="width: 100; height: 60; filter: blur(2px); transform: translateZ(-50px); background-color: #00ff00"><text text="far"/></box>
             </box>
           </box>
         </box>
       </box>"#;
    let mut ui = ui_with("", markup);
    let page = ui.find("page").unwrap();
    assert_eq!(ui.frame.max_scroll(page), (0.0, 600.0), "the page is the viewport");
    let versions = |l: &DisplayList| layers(&l.flatten()).iter().map(|l| l.cache).collect::<Vec<_>>();
    let before = versions(&frame(&mut ui));
    assert_eq!(before.len(), 2);
    ui.input(Input::PointerMove { x: 300.0, y: 250.0 });
    ui.input(Input::Wheel { dx: 0.0, dy: 40.0 });
    assert_eq!(ui.scroll_offset(page), (0.0, 40.0));
    let list = frame(&mut ui);
    assert_eq!(versions(&list), before, "the layers only move");
    ui.frame.invalidate();
    let fresh = frame(&mut ui);
    let strip = |l: &DisplayList| {
        let mut flat = l.flatten();
        flat.cmds.iter_mut().for_each(|c| {
            if let Cmd::PushLayer(layer) = c {
                layer.cache = None;
            }
        });
        flat
    };
    assert!(strip(&list) == strip(&fresh), "the same picture as a fresh paint");
}

#[test]
fn a_filter_animation_keeps_the_picture_and_blends_function_by_function() {
    let mut ui = ui_with(".panel { filter: blur(0px) brightness(1); transition: filter 100ms linear } .panel.soft { filter: blur(10px) brightness(0.5) }", PANEL);
    let panel = ui.find("panel").unwrap();
    ui.toggle_class(panel, "soft").unwrap();
    // (the class change itself records the layer once more)
    let before = frame(&mut ui);
    ui.set_time(0.05);
    let half = frame(&mut ui);
    let e = ui.layout(panel).unwrap().style.paint.effects.clone().expect("effects");
    assert_eq!(e.filter.0, [FilterFn::Blur(5.0), FilterFn::Brightness(0.75)]);
    assert!(Arc::ptr_eq(&chunk(&before), &chunk(&half)), "only the filter changes: the content is kept");
    assert_eq!(layers(&before)[0].cache, layers(&half)[0].cache);
    assert!(matches!(layers(&half)[0].filter.as_ref().unwrap()[0], FilterOp::Blur(s) if s == 5.0));

    // from none: the missing functions count as ones that change nothing
    let mut ui = ui_with(".panel { transition: filter 100ms linear, backdrop-filter 100ms linear } .panel.soft { filter: grayscale(1) blur(8px); backdrop-filter: blur(20px) }", PANEL);
    let panel = ui.find("panel").unwrap();
    frame(&mut ui);
    ui.toggle_class(panel, "soft").unwrap();
    ui.update(400.0, 300.0);
    ui.set_time(0.025);
    frame(&mut ui);
    let e = ui.layout(panel).unwrap().style.paint.effects.clone().expect("effects");
    assert_eq!(e.filter.0, [FilterFn::Grayscale(0.25), FilterFn::Blur(2.0)]);
    assert_eq!(e.backdrop.0, [FilterFn::Blur(5.0)]);
    // lists that do not match switch at the end
    let mut ui = ui_with(".panel { filter: blur(4px); transition: filter 100ms linear } .panel.soft { filter: sepia(1) }", PANEL);
    let panel = ui.find("panel").unwrap();
    frame(&mut ui);
    ui.toggle_class(panel, "soft").unwrap();
    ui.update(400.0, 300.0);
    ui.set_time(0.05);
    frame(&mut ui);
    assert_eq!(ui.layout(panel).unwrap().style.paint.effects.as_ref().unwrap().filter.0, [FilterFn::Blur(4.0)]);
    ui.set_time(0.2);
    frame(&mut ui);
    assert_eq!(ui.layout(panel).unwrap().style.paint.effects.as_ref().unwrap().filter.0, [FilterFn::Sepia(1.0)]);
}

#[test]
fn clip_path_shapes_of_one_kind_animate_and_keyframes_read_filters() {
    let css = ".panel { clip-path: inset(0px round 0px); transition: clip-path 100ms linear } .panel.cut { clip-path: inset(20px 40px round 10px) }
               @keyframes glow { from { filter: blur(0px) } to { filter: blur(8px) } }";
    let mut ui = ui_with(css, PANEL);
    let panel = ui.find("panel").unwrap();
    frame(&mut ui);
    ui.toggle_class(panel, "cut").unwrap();
    ui.update(400.0, 300.0);
    ui.set_time(0.05);
    frame(&mut ui);
    let shape = ui.layout(panel).unwrap().style.paint.effects.as_ref().unwrap().clip_path.clone().unwrap();
    let ClipPath::Shape(rf_core::effects::BasicShape::Inset { top, right, radii, .. }, _) = shape else { panic!("an inset") };
    assert_eq!((top.px, right.px, radii[0][0].px), (10.0, 20.0, 5.0));

    let a = ui.find("a").unwrap();
    ui.set(a, "animation", "glow 1s linear forwards").unwrap();
    ui.update(400.0, 300.0);
    ui.set_time(0.55);
    frame(&mut ui);
    let f = ui.layout(a).unwrap().style.paint.effects.as_ref().expect("the keyframes bring a filter").filter.0.clone();
    assert!(matches!(f[..], [FilterFn::Blur(s)] if (s - 4.0).abs() < 0.5), "{f:?}");
}

#[test]
fn a_click_outside_the_clip_path_misses() {
    let markup = r#"<box id="page" style="width: 400; height: 300">
         <box id="disc" style="width: 100; height: 100; background-color: #ff0000; clip-path: circle(50px at 50% 50%)">
           <box id="child" style="width: 100; height: 100"/>
         </box>
       </box>"#;
    let mut ui = ui_with("", markup);
    let (page, child) = (ui.find("page").unwrap(), ui.find("child").unwrap());
    assert_eq!(ui.hit_test(50.0, 50.0), Some(child), "inside the circle");
    assert_eq!(ui.hit_test(4.0, 4.0), Some(page), "the corner of the box is outside the circle");
    let disc = ui.find("disc").unwrap();
    ui.set_style(disc, "clip-path: polygon(0 0, 100% 0, 0 100%)").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(ui.hit_test(20.0, 20.0), Some(child));
    assert_eq!(ui.hit_test(90.0, 90.0), Some(page), "below the diagonal");
    ui.set_style(disc, "clip-path: inset(0 50% 0 0)").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!((ui.hit_test(20.0, 50.0), ui.hit_test(80.0, 50.0)), (Some(child), Some(page)));
    // a path with a hole (even-odd)
    ui.set_style(disc, "clip-path: path(evenodd, 'M 0 0 H 100 V 100 H 0 Z M 25 25 H 75 V 75 H 25 Z')").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!((ui.hit_test(10.0, 10.0), ui.hit_test(50.0, 50.0)), (Some(child), Some(page)), "the hole is not hit");
    // shape(): a triangle in percentages
    ui.set_style(disc, "clip-path: shape(from 0 0, line to 100% 0, line to 0 100%, close)").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!((ui.hit_test(20.0, 20.0), ui.hit_test(90.0, 90.0)), (Some(child), Some(page)));
    // an SVG clipPath, in the units of the box
    ui.add_svg("clips", r#"<svg xmlns="http://www.w3.org/2000/svg"><clipPath id="left" clipPathUnits="objectBoundingBox"><rect x="0" y="0" width="0.5" height="1"/></clipPath></svg>"#).unwrap();
    ui.set_style(disc, "clip-path: url(#left)").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!((ui.hit_test(20.0, 50.0), ui.hit_test(80.0, 50.0)), (Some(child), Some(page)));
    // a url to nothing: no clip, as in CSS
    ui.set_style(disc, "clip-path: url(#nothing)").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(ui.hit_test(80.0, 50.0), Some(child));
}

#[test]
fn clip_paths_of_every_kind_cut_the_picture() {
    // boxes of 100 x 100 with a 10 px border and 10 px padding, red, on white
    let markup = r#"<box style="width: 400; height: 300; background-color: #ffffff; flex-direction: row; align-items: flex-start">
         <box class="c" id="p" style="clip-path: path('M 0 0 L 100 0 L 0 100 Z')"/>
         <box class="c" id="b" style="clip-path: content-box"/>
         <box class="c" id="u" style="clip-path: url(#half)"/>
         <box class="c" id="r" style="clip-path: inset(0 round 50px 0 0 0)"/>
       </box>"#;
    let css = ".c { width: 100; height: 100; flex-shrink: 0; border: 10px solid #ff0000; padding: 10px; background-color: #ff0000 }";
    let mut ui = Ui::with_threads(1);
    ui.add_svg("clips", r#"<svg xmlns="http://www.w3.org/2000/svg"><clipPath id="half"><rect x="0" y="50" width="100" height="50"/></clipPath></svg>"#).unwrap();
    ui.set_stylesheet("t", css).unwrap();
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let s = ui.render(400, 300, 1.0);
    let red = |x: u32, y: u32| s.pixel(x, y) == 0xFFFF_0000;
    // path(): the top left triangle
    assert!(red(10, 10) && !red(90, 90));
    // content-box: the border and the padding are cut away
    assert!(!red(105, 5) && !red(115, 15) && red(150, 50));
    // url(): the bottom half (user space: the border box)
    assert!(!red(250, 25) && red(250, 75));
    // one round corner (top left): a mask
    assert!(!red(302, 2) && red(397, 2) && red(302, 97));
    assert!(ui.take_warnings().is_empty());
}

#[test]
fn masks_and_shapes_cut_the_picture() {
    // an ellipse: the middle shows, the corners do not
    let markup = r#"<box id="page" style="width: 400; height: 300; background-color: #ffffff; flex-direction: column">
         <box id="e" style="width: 200; height: 100; background-color: #ff0000; clip-path: ellipse(50% 50% at 50% 50%)"/>
         <box id="g" style="width: 200; height: 100; background-color: #0000ff; mask-image: linear-gradient(to right, #000000, transparent)"/>
         <box id="r" style="width: 200; height: 100; background-color: #00ff00; mask-image: radial-gradient(ellipse at center, #000000 0%, #000000 40%, transparent 60%)"/>
       </box>"#;
    let mut ui = ui_with("", markup);
    let s = ui.render(400, 300, 1.0);
    let rgb = |x: u32, y: u32| {
        let c = s.pixel(x, y);
        ((c >> 16) & 0xFF, (c >> 8) & 0xFF, c & 0xFF)
    };
    assert_eq!(rgb(100, 50), (255, 0, 0), "the middle of the ellipse");
    assert_eq!(rgb(3, 3), (255, 255, 255), "its corner is cut");
    assert_eq!(rgb(197, 97), (255, 255, 255));
    // the gradient mask: blue on the left, white on the right
    let (left, middle, right) = (rgb(4, 150), rgb(100, 150), rgb(196, 150));
    assert!(left.0 < 12 && left.2 == 255, "{left:?}");
    assert!((110..146).contains(&middle.0) && middle.2 == 255, "{middle:?}");
    assert!(right.0 > 243, "{right:?}");
    // the radial mask is an ellipse like the box: full in the middle,
    // gone at the middle of each side (0.5 / 0.707 of the way is past 60%)
    assert_eq!(rgb(100, 250), (0, 255, 0));
    assert_eq!(rgb(2, 250), (255, 255, 255));
    assert_eq!(rgb(100, 202), (255, 255, 255));
}

/// The gradient border of many web pages: `mask: linear-gradient(#000 0 0)
/// content-box exclude, linear-gradient(#000 0 0)` on a box with
/// `border-radius: 18px; padding: 4px`. A mask layer is cut to its
/// `mask-clip` box with the curves of that box, as a background is: the
/// content box has corners of 18 - 4 = 14 px. So a ring of 4 px stays, round
/// on both sides, also in the corners (with square corners on the content
/// box, the ring is 1 px thin in each corner).
#[test]
fn a_mask_layer_is_cut_to_its_box_with_its_curves() {
    let markup = r#"<box style="width: 400; height: 300; background-color: #ffffff; padding: 10">
         <box style="width: 150; height: 150; padding: 4px; border-radius: 18px; background-color: #ff0000;
                     mask: linear-gradient(#000 0 0) content-box exclude, linear-gradient(#000 0 0)"/>
       </box>"#;
    let mut ui = ui_with("", markup);
    let s = ui.render(400, 300, 1.0);
    let red = |x: f32, y: f32| s.pixel(10 + x as u32, 10 + y as u32) == 0xFFFF_0000;
    // the straight sides: 4 px of ring, then the hole
    assert!(red(2.0, 75.0) && !red(6.0, 75.0) && red(75.0, 2.0) && !red(75.0, 6.0));
    // the corner: on the diagonal, the ring runs from 18 - 18/sqrt(2) = 5.3
    // to 18 - 14/sqrt(2) = 8.1 px (the hole's curve has its centre at 18,18)
    assert!(red(6.5, 6.5), "the ring is 4 px wide in the corner too");
    assert!(!red(9.5, 9.5) && !red(4.0, 4.0));
    // the other corners
    assert!(red(150.0 - 7.5, 6.5) && red(6.5, 150.0 - 7.5) && red(150.0 - 7.5, 150.0 - 7.5));
    assert!(ui.take_warnings().is_empty());
}

#[test]
fn wrong_effect_values_warn_and_count_as_not_set() {
    let mut ui = ui_with(".panel { filter: blur(4px) glow(2); clip-path: star(5); mask-image: sweep-gradient(red, blue) }", PANEL);
    let panel = ui.find("panel").unwrap();
    assert!(ui.layout(panel).unwrap().style.paint.effects.is_none());
    let w = ui.take_warnings().join("\n");
    assert!(w.contains("filter: 'glow' is not one of blur"), "{w}");
    assert!(w.contains("clip-path: 'star(5)' is not none, inset(...)"), "{w}");
    assert!(w.contains("mask-image: 'sweep-gradient(red, blue)' is not none"), "{w}");
}

#[test]
fn isolation_makes_a_group_for_blend_modes_and_a_stacking_context() {
    // a green child that multiplies, over a red page: green times red is black
    let markup = |iso: &str| {
        format!(
            r#"<box style="width: 400; height: 300; background-color: #ff0000">
                 <box id="group" style="width: 200; height: 100; isolation: {iso}">
                   <box style="width: 100; height: 100; background-color: #00ff00; mix-blend-mode: multiply"/>
                 </box>
               </box>"#
        )
    };
    let mut ui = ui_with("", &markup("auto"));
    assert_eq!(ui.render(400, 300, 1.0).pixel(50, 50), 0xFF00_0000, "not isolated: the child mixes with the page");
    let mut ui = ui_with("", &markup("isolate"));
    let list = frame(&mut ui);
    let found = layers(&list);
    assert_eq!(found.len(), 1, "the group (the child that blends is inside its chunk)");
    assert_eq!((found[0].blend, found[0].opacity, found[0].filter.is_none()), (BlendMode::Normal, 1.0, true), "the group changes nothing by itself");
    assert_eq!(layers(&chunk(&list)).first().map(|l| l.blend), Some(BlendMode::Multiply));
    assert_eq!(ui.render(400, 300, 1.0).pixel(50, 50), 0xFF00_FF00, "isolated: the child mixes inside the group only");
    assert!(ui.take_warnings().is_empty());

    // a stacking context: a child with a negative z-index stays above the node's own background
    let markup = |iso: &str| {
        format!(
            r#"<box style="width: 400; height: 300; background-color: #ffffff">
                 <box style="width: 200; height: 100; background-color: #0000ff; isolation: {iso}">
                   <box style="position: relative; z-index: -1; width: 100; height: 100; background-color: #00ff00"/>
                 </box>
               </box>"#
        )
    };
    let mut ui = ui_with("", &markup("auto"));
    assert_eq!(ui.render(400, 300, 1.0).pixel(50, 50), 0xFF00_00FF, "not isolated: the child is behind its parent");
    let mut ui = ui_with("", &markup("isolate"));
    assert_eq!(ui.render(400, 300, 1.0).pixel(50, 50), 0xFF00_FF00, "isolated: the child is in the node's own stacking context");
}

#[test]
fn mask_layers_read_every_mask_property_and_the_webkit_spellings() {
    use rf_core::deco::BgBox;
    use rf_core::effects::{Composite, MaskMode};
    let css = ".panel { -webkit-mask: url(a.png) center / 10px 20px no-repeat padding-box, linear-gradient(red, blue) luminance no-clip;
                        -webkit-mask-composite: source-in, xor; mask-origin: content-box, fill-box }";
    let ui = ui_with(css, PANEL);
    let panel = ui.find("panel").unwrap();
    let e = ui.layout(panel).unwrap().style.paint.effects.clone().unwrap();
    assert_eq!(e.masks.len(), 2);
    let (a, b) = (&e.masks[0], &e.masks[1]);
    assert_eq!((a.layer.clip, a.layer.origin, a.no_clip, a.composite, a.mode), (BgBox::Padding, BgBox::Content, false, Composite::Intersect, MaskMode::MatchSource));
    assert_eq!((b.layer.origin, b.no_clip, b.composite, b.mode), (BgBox::Content, true, Composite::Exclude, MaskMode::Luminance));
    assert_eq!(a.layer.size, rf_core::deco::BgSize::Size(Some(rf_core::effects::Len::px(10.0)), Some(rf_core::effects::Len::px(20.0))));
    let mut ui = ui_with(".panel { mask-image: linear-gradient(red, blue); mask-composite: sideways }", PANEL);
    let w = ui.take_warnings().join("\n");
    assert!(w.contains("mask-composite: 'sideways'"), "{w}");
}

#[test]
fn mask_layers_are_drawn_bottom_up_with_their_composite_and_change_with_their_properties() {
    // a red box; the top layer covers the left half, the bottom one the top half
    let css = "#m { width: 200; height: 100; background-color: #ff0000;
                    mask: linear-gradient(#000, #000) left / 50% 100% no-repeat, linear-gradient(#000, #000) top / 100% 50% no-repeat }
               #m.sub { mask-composite: subtract, add }
               #m.lum { mask: linear-gradient(white, white) luminance }
               #m.lum.dark { mask: linear-gradient(black, black) luminance }";
    let markup = r#"<box style="width: 400; height: 300; background-color: #ffffff"><box id="m"/></box>"#;
    let mut ui = ui_with(css, markup);
    let m = ui.find("m").unwrap();
    let quarters = |ui: &mut Ui| {
        let s = ui.render(400, 300, 1.0);
        [(50, 25), (150, 25), (50, 75), (150, 75)].map(|(x, y)| s.pixel(x, y) == 0xFFFF_0000)
    };
    assert_eq!(quarters(&mut ui), [true, true, true, false], "add: both layers");
    // the composite changes: the mask is made again
    ui.set_class(m, "sub", true).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(quarters(&mut ui), [false, false, true, false], "subtract: the left half without the top half");
    let list = frame(&mut ui);
    let mask = layers(&list)[0].mask.as_ref().unwrap().flatten();
    assert!(layers(&mask).iter().any(|l| l.blend == BlendMode::SourceOut), "the top layer is put on with source-out");
    // luminance: white shows, black hides, whatever the alpha is
    ui.set_class(m, "sub", false).unwrap();
    ui.set_class(m, "lum", true).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(quarters(&mut ui), [true; 4], "white shows");
    ui.set_class(m, "dark", true).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(ui.render(400, 300, 1.0).pixel(150, 75), 0xFFFF_FFFF, "black hides");
    assert!(ui.take_warnings().is_empty());
}

#[test]
fn the_positions_and_sizes_of_mask_layers_animate_layer_by_layer() {
    let css = "#m { width: 200; height: 100; background-color: #ff0000; transition: mask-position 100ms linear, mask-size 100ms linear;
                    mask-image: linear-gradient(#000, #000), linear-gradient(#000, #000); mask-repeat: no-repeat;
                    mask-size: 10px 10px, 20px 20px; mask-position: 0 0, 100px 0 }
               #m.on { mask-size: 30px 30px, 40px 40px; mask-position: 100px 50px, 0 50px }";
    let markup = r#"<box style="width: 400; height: 300"><box id="m"/></box>"#;
    let mut ui = ui_with(css, markup);
    let m = ui.find("m").unwrap();
    ui.set_class(m, "on", true).unwrap();
    ui.update(400.0, 300.0);
    ui.set_time(0.05);
    ui.update(400.0, 300.0);
    let e = ui.layout(m).unwrap().style.paint.effects.clone().unwrap();
    let px = rf_core::effects::Len::px;
    assert_eq!([e.masks[0].layer.x, e.masks[0].layer.y, e.masks[1].layer.x, e.masks[1].layer.y], [px(50.0), px(25.0), px(50.0), px(25.0)]);
    assert_eq!(e.masks[1].layer.size, rf_core::deco::BgSize::Size(Some(px(30.0)), Some(px(30.0))));
    // keyframes with a list of positions
    let css = "@keyframes k { from { mask-position: 0 0, 0 0 } to { mask-position: 100px 0, 0 100px } }
               #m { width: 200; height: 100; mask-image: linear-gradient(#000, #000), radial-gradient(#000, #0000); mask-size: 10px 10px; mask-repeat: no-repeat; animation: k 1s linear }";
    let mut ui = ui_with(css, markup);
    ui.set_time(0.5);
    ui.update(400.0, 300.0);
    let e = ui.layout(ui.find("m").unwrap()).unwrap().style.paint.effects.clone().unwrap();
    assert_eq!([e.masks[0].layer.x, e.masks[1].layer.y], [px(50.0), px(50.0)]);
}

/// A repeating gradient in a mask repeats from its first stop to its last
/// (it was drawn once, then its last color to the end of the box), also with
/// mask-mode: luminance and for a radial gradient.
#[test]
fn repeating_mask_gradients_repeat_their_stops() {
    let markup = r#"<box style="width: 400; height: 300; background-color: #ffffff"><box id="m"/></box>"#;
    let red = |s: &rf_render::Surface, x: u32, y: u32| s.pixel(x, y) == 0xFFFF_0000;
    for mask in ["repeating-linear-gradient(90deg, #000 0 20px, transparent 20px 40px)", "repeating-linear-gradient(90deg, white 0 20px, black 20px 40px) luminance"] {
        let mut ui = ui_with(&format!("#m {{ width: 200; height: 100; background-color: #ff0000; mask: {mask} }}"), markup);
        let s = ui.render(400, 300, 1.0);
        let shown: Vec<bool> = [10, 30, 50, 70, 130, 150, 170, 190].iter().map(|&x| red(&s, x, 50)).collect();
        assert_eq!(shown, [true, false, true, false, true, false, true, false], "{mask}");
    }
    // rings 10 px wide from the centre (100, 50) of the box
    let mut ui = ui_with("#m { width: 200; height: 100; background-color: #ff0000; mask-image: repeating-radial-gradient(circle, #000 0 10px, transparent 10px 20px) }", markup);
    let s = ui.render(400, 300, 1.0);
    let shown: Vec<bool> = [105, 115, 125, 135, 145].iter().map(|&x| red(&s, x, 50)).collect();
    assert_eq!(shown, [true, false, true, false, true]);
    assert!(ui.take_warnings().is_empty());
}

#[test]
fn clip_path_with_calc_follows_the_box_and_animates() {
    // the slanted tab of a web app: calc() in a point, and a box that is resized
    let markup = r#"<box style="width: 400; height: 300; background-color: #ffffff; flex-direction: column; align-items: flex-start">
         <box id="tab" class="tab"/>
       </box>"#;
    let css = ".tab { width: 120; height: 24; background-color: #000000; clip-path: polygon(0 0, calc(100% - 14px) 0, 100% 100%, 0 100%); transition: clip-path 100ms linear }
               .wide { width: 200 } .deep { clip-path: polygon(0 0, calc(100% - 34px) 0, 100% 100%, 0 100%) }";
    let black = |ui: &mut Ui, x: u32, y: u32| ui.render(400, 300, 1.0).pixel(x, y) == 0xFF00_0000;
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", css).unwrap();
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(400.0, 300.0);
    let tab = ui.find("tab").unwrap();
    // 120 wide: the top right corner is at 106; at the top row the cut is outside
    assert!(black(&mut ui, 100, 1) && !black(&mut ui, 112, 1) && black(&mut ui, 112, 22) && !black(&mut ui, 125, 12));
    assert!(ui.take_warnings().is_empty());
    // a hit test follows the cut
    assert_ne!(ui.hit_test(112.0, 1.0), Some(tab));
    assert_eq!(ui.hit_test(100.0, 12.0), Some(tab));
    // resize: the cut is made again for the new width (incremental)
    ui.toggle_class(tab, "wide").unwrap();
    ui.update(400.0, 300.0);
    assert!(black(&mut ui, 112, 1) && black(&mut ui, 185, 1) && !black(&mut ui, 192, 1) && !black(&mut ui, 199, 1) && black(&mut ui, 195, 23));
    // ... and the same as a page that starts with this width (full)
    let mut full = Ui::with_threads(1);
    full.set_stylesheet("t", css).unwrap();
    let root = full.load_markup(markup).unwrap();
    full.set_root(root).unwrap();
    let t = full.find("tab").unwrap();
    full.toggle_class(t, "wide").unwrap();
    full.set_time(0.0);
    full.update(400.0, 300.0);
    assert_eq!(ui.render(400, 300, 1.0).pixels(), full.render(400, 300, 1.0).pixels());
    // a transition between two such shapes: half way, the corner is at 186 - 10
    ui.toggle_class(tab, "deep").unwrap();
    ui.update(400.0, 300.0);
    ui.set_time(0.05);
    ui.update(400.0, 300.0);
    // (at 50 ms the point is 24 px in from the right: x 176 at the top row)
    assert!(black(&mut ui, 170, 1) && !black(&mut ui, 182, 1));
    ui.set_time(0.5);
    ui.update(400.0, 300.0);
    assert!(black(&mut ui, 160, 1) && !black(&mut ui, 170, 1));
}
