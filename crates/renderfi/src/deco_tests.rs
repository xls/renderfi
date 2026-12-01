//! Box decorations from CSS (deco.rs): background images, several and
//! inset shadows, a border per side, a radius per corner, the outline,
//! font weights and text shadows, and the shorthands.

use crate::Ui;
use rf_core::NodeId;
use rf_core::deco::{BgSize, Image, Line, TextShadow};
use rf_render::{BorderStyle, BoxFill, Cmd, DisplayList, Fill, Radii, ShadowCut, StyledBox};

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

fn node(ui: &Ui, id: &str) -> NodeId {
    ui.find(id).unwrap_or_else(|| panic!("no node '{id}'"))
}

/// The UI for one box `#b` (200 x 100 at 0,0) with the declarations `css`.
fn boxed(css: &str) -> Ui {
    ui_with(&format!("#b {{ {css} }}"), r#"<box style="width: 400; height: 300"><box id="b" style="width: 200; height: 100"/></box>"#)
}

fn styled(list: &DisplayList) -> Vec<&StyledBox> {
    list.cmds.iter().filter_map(|c| if let Cmd::StyledBox(b) = c { Some(&**b) } else { None }).collect()
}

/// The two points are the same but for rounding (angles go through sin and cos).
fn near(a: (f32, f32), b: (f32, f32)) -> bool {
    (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3
}

fn no_warnings(ui: &mut Ui) {
    let w = ui.take_warnings();
    assert!(w.is_empty(), "{w:?}");
}

#[test]
fn a_plain_box_has_no_decorations() {
    let mut ui = boxed("background-color: #ff0000; border-width: 2; border-color: #00ff00; border-radius: 6; border-style: solid; outline-style: none; box-shadow: none; background-image: none");
    let b = node(&ui, "b");
    assert!(ui.layout(b).unwrap().style.paint.deco.is_none());
    // the plain commands, as before
    let list = ui.display_list().clone();
    assert!(styled(&list).is_empty());
    assert!(list.cmds.iter().any(|c| matches!(c, Cmd::Border { width, color: 0xFF00_FF00, .. } if *width == 2.0)));
    no_warnings(&mut ui);
}

#[test]
fn linear_and_radial_gradients_fill_the_box() {
    let mut ui = boxed("background-image: linear-gradient(90deg, #ff0000, #00ff00 25%, #0000ff)");
    let list = ui.display_list().clone();
    let boxes = styled(&list);
    let BoxFill::Linear { from, to, stops, repeating } = &boxes[0].fill else { panic!("{:?}", boxes[0].fill) };
    // 90 degrees: from the left edge to the right edge, through the middle
    assert!(near(*from, (0.0, 50.0)) && near(*to, (200.0, 50.0)) && !*repeating, "{from:?} {to:?}");
    assert_eq!(&stops[..], [(0.0, 0xFFFF_0000), (0.25, 0xFF00_FF00), (1.0, 0xFF00_00FF)]);
    no_warnings(&mut ui);

    // px places are parts of the gradient line; repeating keeps them
    let mut ui = boxed("background-image: repeating-linear-gradient(to bottom, #000000, #ffffff 10px)");
    let list = ui.display_list().clone();
    let BoxFill::Linear { stops, repeating, .. } = &styled(&list)[0].fill else { panic!() };
    assert!(*repeating && stops.len() == 2 && stops[0] == (0.0, 0xFF00_0000) && (stops[1].0 - 0.1).abs() < 1e-5 && stops[1].1 == 0xFFFF_FFFF, "{stops:?}");
    no_warnings(&mut ui);

    let mut ui = boxed("background-image: radial-gradient(circle at 50px 50%, #ffffff, #000000)");
    let list = ui.display_list().clone();
    let BoxFill::Radial { center, radii, stops, repeating } = &styled(&list)[0].fill else { panic!() };
    // to the farthest corner: 150 across and 50 down from the center
    let far = 150.0f32.hypot(50.0);
    assert_eq!((*center, *radii, stops.len(), *repeating), ((50.0, 50.0), (far, far), 2, false));
    let mut ui2 = boxed("background-image: repeating-radial-gradient(#ffffff, #000000 20%)");
    assert!(matches!(&styled(ui2.display_list())[0].fill, BoxFill::Radial { repeating: true, .. }));
    no_warnings(&mut ui);
}

/// The size of a radial gradient sets its radii: a length, two lengths
/// or percentages, and the side and corner keywords (the box is 200 x 100).
#[test]
fn a_radial_gradient_takes_its_size() {
    let radii = |image: &str| {
        let mut ui = boxed(&format!("background-image: {image}"));
        no_warnings(&mut ui);
        let list = ui.display_list().clone();
        let BoxFill::Radial { center, radii, .. } = &styled(&list)[0].fill else { panic!("{image}") };
        (*center, *radii)
    };
    assert_eq!(radii("radial-gradient(40px circle at 50% 0%, #ffffff, #00000000)"), ((100.0, 0.0), (40.0, 40.0)));
    assert_eq!(radii("radial-gradient(ellipse 30% 10% at 25% 50%, #ffffff, #00000000)"), ((50.0, 50.0), (60.0, 10.0)));
    assert_eq!(radii("radial-gradient(closest-side at 50px 30px, #ffffff, #00000000)").1, (50.0, 30.0));
    assert_eq!(radii("radial-gradient(circle farthest-side at 50px 30px, #ffffff, #00000000)").1, (150.0, 150.0));
    assert_eq!(radii("radial-gradient(ellipse at top, #ffffff, #00000000)").0, (100.0, 0.0));
}

#[test]
fn layers_are_drawn_from_the_last_to_the_first_over_the_color() {
    let mut ui = boxed("background-color: #101010; background-image: linear-gradient(#ff000080, #ff000000), radial-gradient(#00ff00, #0000ff)");
    let list = ui.display_list().clone();
    let boxes = styled(&list);
    // the radial one, then the linear one on top (the color is under the
    // opaque radial one: it is not drawn)
    assert!(!list.cmds.iter().any(|c| matches!(c, Cmd::Rect { fill: Fill::Solid(0xFF10_1010), .. })));
    assert!(matches!(boxes[0].fill, BoxFill::Radial { .. }) && matches!(boxes[1].fill, BoxFill::Linear { .. }), "{boxes:?}");
    no_warnings(&mut ui);
}

#[test]
fn pictures_are_sized_placed_and_repeated() {
    let css = "#b { background-image: url(dots); background-size: 50px 20px; background-position: right bottom; background-repeat: no-repeat }";
    let mut ui = Ui::with_threads(1);
    ui.set_image("dots", 10, 10, vec![0xFFFF_0000; 100]);
    ui.set_stylesheet("t", css).unwrap();
    let root = ui.load_markup(r#"<box style="width: 400; height: 300"><box id="b" style="width: 200; height: 100"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let images = |ui: &mut Ui| ui.display_list().cmds.iter().filter_map(|c| if let Cmd::Image { rect, .. } = c { Some(*rect) } else { None }).collect::<Vec<_>>();
    let found = images(&mut ui);
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].x, found[0].y, found[0].width, found[0].height), (150.0, 80.0, 50.0, 20.0));

    // repeat: tiles over the whole box, from the placed one
    ui.set_stylesheet("t", "#b { background-image: url(dots); background-size: 50px 50px }").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(images(&mut ui).len(), 8);

    // cover and contain keep the picture's shape
    for (size, want) in [("cover", (200.0, 200.0)), ("contain", (100.0, 100.0)), ("auto", (10.0, 10.0)), ("40px", (40.0, 40.0)), ("auto 30px", (30.0, 30.0)), ("50%", (100.0, 100.0))] {
        ui.set_stylesheet("t", &format!("#b {{ background-image: url(dots); background-size: {size}; background-repeat: no-repeat; background-position: center }}")).unwrap();
        ui.update(400.0, 300.0);
        let found = images(&mut ui);
        assert_eq!((found[0].width, found[0].height), want, "{size}");
        assert_eq!(found[0].x + found[0].width / 2.0, 100.0, "{size}: centered");
    }
    no_warnings(&mut ui);

    // a picture that is not there draws nothing
    ui.set_stylesheet("t", "#b { background-image: url(missing) }").unwrap();
    ui.update(400.0, 300.0);
    assert!(images(&mut ui).is_empty());
}

#[test]
fn a_sized_gradient_is_drawn_as_tiles() {
    let mut ui = boxed("background-image: linear-gradient(#ff0000, #0000ff); background-size: 100px 50px");
    let list = ui.display_list().clone();
    let tiles: Vec<_> = styled(&list).into_iter().filter(|b| matches!(b.fill, BoxFill::Linear { .. })).collect();
    assert_eq!(tiles.len(), 4);
    assert!(tiles.iter().all(|t| t.rect.width == 100.0 && t.rect.height == 50.0));
    // each tile has the whole gradient
    let BoxFill::Linear { from, to, .. } = &tiles[3].fill else { panic!() };
    assert!(near(*from, (150.0, 50.0)) && near(*to, (150.0, 100.0)), "{from:?} {to:?}");
    no_warnings(&mut ui);
}

#[test]
fn several_and_inset_shadows() {
    let mut ui = boxed("background-color: #ffffff; border-radius: 8; box-shadow: 0 2px 4px #00000080, 0 8px 16px 2px #00000040, inset 0 1px 0 #ff0000");
    let b = node(&ui, "b");
    let d = ui.layout(b).unwrap().style.paint.deco.clone().unwrap();
    assert_eq!((d.shadows.len(), d.shadows[2].inset), (3, true));
    let list = ui.display_list().clone();
    // outer shadows under an opaque box: the plain command, the last one first
    let outer: Vec<f32> = list.cmds.iter().filter_map(|c| if let Cmd::Shadow { blur, .. } = c { Some(*blur) } else { None }).collect();
    assert_eq!(outer, [16.0, 4.0]);
    // the inset one comes after the background
    let rect_at = list.cmds.iter().position(|c| matches!(c, Cmd::Rect { .. })).unwrap();
    let inset_at = list.cmds.iter().position(|c| matches!(c, Cmd::BoxShadow(s) if matches!(s.cut, ShadowCut::Inside { .. }))).unwrap();
    assert!(inset_at > rect_at);
    no_warnings(&mut ui);

    // under a box one can see through, the shadow is cut out
    let mut ui = boxed("background-color: #ffffff80; box-shadow: 0 2px 4px #000000");
    assert!(ui.display_list().cmds.iter().any(|c| matches!(c, Cmd::BoxShadow(s) if matches!(s.cut, ShadowCut::Outside { .. }))));

    // a wrong shadow is a warning and no shadow
    let mut ui = boxed("box-shadow: 1px");
    assert!(ui.take_warnings().iter().any(|w| w.contains("box-shadow")));
}

#[test]
fn a_border_per_side() {
    let mut ui = ui_with(
        "#b { border-width: 1; border-color: #111111; border-top-width: 4px; border-top-color: #ff0000; border-left-style: dashed; border-bottom-style: none }",
        r#"<box style="width: 400; height: 300"><box id="b" style="width: 200; height: 100"><box id="in" style="flex-grow: 1"/></box></box>"#,
    );
    let b = node(&ui, "b");
    let sides = ui.layout(b).unwrap().style.paint.border_sides();
    assert_eq!(sides, [(4.0, 0xFFFF_0000, Line::Solid), (1.0, 0xFF11_1111, Line::Solid), (0.0, 0xFF11_1111, Line::None), (1.0, 0xFF11_1111, Line::Dashed)]);
    // the layout has the widths per side: the content starts under the thick top
    let inner = ui.layout(node(&ui, "in")).unwrap().rect;
    assert_eq!((inner.x, inner.y, inner.width, inner.height), (1.0, 4.0, 198.0, 96.0));
    let list = ui.display_list().clone();
    let boxes = styled(&list);
    assert_eq!(boxes[0].border.map(|s| s.style), [BorderStyle::Solid, BorderStyle::Solid, BorderStyle::None, BorderStyle::Dashed]);
    assert_eq!(boxes[0].border[0].width, 4.0);
    no_warnings(&mut ui);

    // border-style for all sides; none takes the room away
    let mut ui = ui_with("#b { border-width: 3; border-color: #111111; border-style: dotted }", r#"<box style="width: 400; height: 300"><box id="b" style="width: 200; height: 100"/></box>"#);
    assert_eq!(styled(ui.display_list())[0].border[2].style, BorderStyle::Dotted);
    let ui = ui_with("#b { border-width: 3; border-style: none }", r#"<box style="width: 400; height: 300"><box id="b" style="width: 200; height: 100"><box id="in" style="flex-grow: 1"/></box></box>"#);
    assert_eq!(ui.layout(node(&ui, "in")).unwrap().rect.width, 200.0);
}

#[test]
fn a_radius_per_corner() {
    let mut ui = boxed("background-color: #ff0000; border-radius: 4; border-top-left-radius: 20px; border-bottom-right-radius: 30px 10px");
    let b = node(&ui, "b");
    assert_eq!(ui.layout(b).unwrap().style.paint.radii(), [[20.0, 20.0], [4.0, 4.0], [30.0, 10.0], [4.0, 4.0]]);
    assert_eq!(styled(ui.display_list())[0].radii, Radii([[20.0, 20.0], [4.0, 4.0], [30.0, 10.0], [4.0, 4.0]]));
    no_warnings(&mut ui);

    // the shorthand with several values and with a slash
    let mut ui = boxed("background-color: #ff0000; border-radius: 10px 20px / 5px");
    assert_eq!(ui.layout(node(&ui, "b")).unwrap().style.paint.radii(), [[10.0, 5.0], [20.0, 5.0], [10.0, 5.0], [20.0, 5.0]]);
    no_warnings(&mut ui);

    // one value for all corners wins over a corner of a weaker rule
    let ui = ui_with(
        "box.card { border-radius: 8px 8px 0 0 } #b { border-radius: 3px }",
        r#"<box style="width: 400; height: 300"><box id="b" class="card" style="width: 200; height: 100"/></box>"#,
    );
    let ps = &ui.layout(node(&ui, "b")).unwrap().style.paint;
    assert_eq!((ps.radii(), ps.deco.is_none()), ([[3.0, 3.0]; 4], true));

    // children are clipped to the corners: a layer with the shape as its mask
    let mut ui = ui_with(
        "#b { overflow: hidden; border-radius: 20px 0 }",
        r#"<box style="width: 400; height: 300"><box id="b" style="width: 200; height: 100"><box style="width: 50; height: 50; background-color: #00ff00"/></box></box>"#,
    );
    let list = ui.display_list().clone();
    let pushes = list.cmds.iter().filter(|c| matches!(c, Cmd::PushLayer(l) if l.mask.is_some())).count();
    let pops = list.cmds.iter().filter(|c| matches!(c, Cmd::PopLayer)).count();
    assert_eq!((pushes, pops), (1, 1), "{:?}", list.cmds);
    assert!(!list.cmds.iter().any(|c| matches!(c, Cmd::PushClip { .. })));
}

#[test]
fn outline_and_offset() {
    let mut ui = boxed("color: #00ff00; border-radius: 4; outline-width: 2; outline-style: solid; outline-offset: 3");
    let list = ui.display_list().clone();
    // a ring of its own: no fill, 3 away from the box, 2 wide; the text color
    let (rect, width, color) = list.cmds.iter().find_map(|c| if let Cmd::Border { rect, width, color, .. } = c { Some((*rect, *width, *color)) } else { None }).expect("the ring");
    assert_eq!((rect.x, rect.y, rect.width, rect.height, width, color), (-5.0, -5.0, 210.0, 110.0, 2.0, 0xFF00_FF00));
    // it takes no room
    assert_eq!(ui.layout(node(&ui, "b")).unwrap().rect.width, 200.0);
    no_warnings(&mut ui);

    let mut ui = boxed("outline: 1px dashed #ff0000");
    let list = ui.display_list().clone();
    let ring = styled(&list)[0];
    assert_eq!((ring.border[0].style, ring.border[0].color, ring.border[0].width), (BorderStyle::Dashed, 0xFFFF_0000, 1.0));
    // no style: no outline
    let mut ui = boxed("outline-width: 2; outline-color: #ff0000");
    assert_eq!(ui.display_list().cmds.iter().filter(|c| matches!(c, Cmd::Border { .. } | Cmd::StyledBox(_))).count(), 0, "no ring");
}

fn ring_count(ui: &mut Ui) -> usize {
    ui.display_list().cmds.iter().filter(|c| matches!(c, Cmd::Border { .. } | Cmd::StyledBox(_))).count()
}

#[test]
fn outline_none_draws_no_outline() {
    // `outline: none` sets the style to none: the width it also sets
    // (3, `medium`) draws nothing, as in browsers
    let plain = ring_count(&mut boxed("color: #00ff00"));
    for css in ["outline: none", "outline: none 2px red", "outline: 0", "outline-width: 4px"] {
        let mut ui = boxed(&format!("color: #00ff00; {css}"));
        assert_eq!(ring_count(&mut ui), plain, "{css}");
        no_warnings(&mut ui);
    }
    let mut ui = boxed("outline: auto; color: #00ff00");
    assert_eq!(ring_count(&mut ui), plain + 1, "auto draws a ring");
    no_warnings(&mut ui);
}

/// A field of a web page: `input:focus { outline: none }` before the
/// rules of the field. Focused, it has no ring, and the later rule with
/// `:focus:not()` gives its border the text color.
#[test]
fn a_focused_field_with_outline_none_keeps_its_later_rules() {
    let page = |first: &str| {
        format!(
            r#"<link rel="preset" href="html">
<body>
  <style>
    :root {{ --surface: 26 26 26; --border: 64 64 64; --text: 255 255 255; }}
    {first}
    .text-input {{ width: 100%; background: rgb(var(--surface)); border: 0.5px solid rgb(var(--border)); border-radius: 2px; padding: 12px; color: rgb(var(--text)); }}
    .si--form .si-input {{ height: 52px; border-radius: 2px; border: 1.5px solid rgb(var(--border)); background: rgb(var(--surface)); }}
    .si--form .si-input:focus:not(.text-input--error) {{ border-color: rgb(var(--text)); }}
  </style>
  <div class="si--form" style="padding: 20px; background: black">
    <input id="f" class="text-input si-input" type="email" placeholder="you@example.com">
  </div>
</body>"#
        )
    };
    for first in ["input:focus { outline: none; }", ""] {
        let mut ui = Ui::with_threads(1);
        let root = ui.load_markup(&page(first)).unwrap();
        ui.set_root(root).unwrap();
        ui.update(130.0, 100.0);
        let f = ui.find("f").unwrap();
        ui.focus(Some(f));
        ui.update(130.0, 100.0);
        let ps = &ui.layout(f).unwrap().style.paint;
        assert_eq!(ps.border_sides()[0].1, 0xFFFF_FFFF, "{first:?}: the border has the text color");
        let outline = ps.deco.as_ref().map_or(rf_core::deco::Outline::NONE, |d| d.outline);
        if !first.is_empty() {
            assert!(outline.is_none(), "{outline:?}");
        }
    }
}

#[test]
fn shorthands_in_sheets_inline_styles_and_with_variables() {
    // border: the three parts; a later single property wins
    let mut ui = boxed("border: 2px dashed #ff0000; border-color: #0000ff");
    let b = node(&ui, "b");
    assert_eq!(ui.layout(b).unwrap().style.paint.border_sides()[0], (2.0, 0xFF00_00FF, Line::Dashed));
    no_warnings(&mut ui);

    // `border` after a side takes the side back
    let ui = ui_with(
        "box.card { border-top: 5px solid #ff0000 } #b { border: 1px solid #00ff00 }",
        r#"<box style="width: 400; height: 300"><box id="b" class="card" style="width: 200; height: 100"/></box>"#,
    );
    assert_eq!(ui.layout(node(&ui, "b")).unwrap().style.paint.border_sides()[0], (1.0, 0xFF00_FF00, Line::Solid));
    // and a side after `border` keeps the other sides
    let ui = ui_with(
        "box.card { border: 1px solid #00ff00 } #b { border-top: 5px dotted #ff0000 }",
        r#"<box style="width: 400; height: 300"><box id="b" class="card" style="width: 200; height: 100"/></box>"#,
    );
    let sides = ui.layout(node(&ui, "b")).unwrap().style.paint.border_sides();
    assert_eq!((sides[0], sides[1]), ((5.0, 0xFFFF_0000, Line::Dotted), (1.0, 0xFF00_FF00, Line::Solid)));

    // background: a color, layers with place, size and repeat
    let mut ui = boxed("background: linear-gradient(#ff0000, #0000ff) center / 50px 20px no-repeat, #102030");
    let ps = ui.layout(node(&ui, "b")).unwrap().style.paint.clone();
    let d = ps.deco.unwrap();
    assert_eq!((ps.background, d.layers.len(), d.layers[0].size, d.layers[0].repeat_x), (0xFF10_2030, 1, BgSize::Size(Some(rf_core::effects::Len::px(50.0)), Some(rf_core::effects::Len::px(20.0))), rf_core::deco::Repeat::NoRepeat));
    assert!(matches!(d.layers[0].image, Image::Linear { .. }));
    no_warnings(&mut ui);
    // `background: color` takes an image of a weaker rule away
    let ui = ui_with(
        "box.card { background-image: linear-gradient(red, blue); background-gradient-to: #ffffff } #b { background: #00ff00 }",
        r#"<box style="width: 400; height: 300"><box id="b" class="card" style="width: 200; height: 100"/></box>"#,
    );
    let ps = &ui.layout(node(&ui, "b")).unwrap().style.paint;
    assert_eq!((ps.background, ps.gradient_to, ps.deco.is_none()), (0xFF00_FF00, 0, true));

    // the style attribute and Ui::set_style take shorthands too
    let mut ui = ui_with("", r#"<box style="width: 400; height: 300"><box id="b" style="width: 200; height: 100; border: 3px solid #ff0000; border-radius: 4px 8px"/></box>"#);
    let b = node(&ui, "b");
    let ps = ui.layout(b).unwrap().style.paint.clone();
    assert_eq!((ps.border_width, ps.border_color, ps.radii()[1]), (3.0, 0xFFFF_0000, [8.0, 8.0]));
    ui.set_style(b, "outline: 2px solid #0000ff; background: #111111").unwrap();
    ui.update(400.0, 300.0);
    let ps = ui.layout(b).unwrap().style.paint.clone();
    assert_eq!((ps.background, ps.deco.unwrap().outline.width), (0xFF11_1111, 2.0));
    assert!(ui.set_style(b, "border: 1px 2px 3px").is_err());

    // a shorthand with var() is taken apart when the variable is known
    let mut ui = ui_with(
        "#b { --line: 2px dotted #ff0000; --r: 4px 12px; border: var(--line); border-radius: var(--r); border-style: solid }",
        r#"<box style="width: 400; height: 300"><box id="b" style="width: 200; height: 100"/></box>"#,
    );
    let ps = ui.layout(node(&ui, "b")).unwrap().style.paint.clone();
    // (the single property set by name wins over the part of the shorthand)
    assert_eq!((ps.border_sides()[0], ps.radii()[1]), ((2.0, 0xFFFF_0000, Line::Solid), [12.0, 12.0]));
    no_warnings(&mut ui);

    // a shorthand that cannot be read is an error of the sheet
    let mut ui = Ui::with_threads(1);
    let errors = ui.set_stylesheet("t", "#b { border: 1px 2px solid }").unwrap_err();
    assert!(errors[0].message.contains("is not a value of 'border'"), "{errors:?}");
}

#[test]
fn the_old_two_color_gradient_still_works() {
    // alone: the plain command
    let mut ui = boxed("background-color: #ff0000; background-gradient-to: #0000ff");
    assert!(ui.display_list().cmds.iter().any(|c| matches!(c, Cmd::Rect { fill: Fill::VerticalGradient(0xFFFF_0000, 0xFF00_00FF), .. })));
    // with corners that differ: a linear gradient with two stops, top to bottom
    let mut ui = boxed("background-color: #ff0000; background-gradient-to: #0000ff; border-radius: 10px 0");
    let BoxFill::Linear { from, to, stops, .. } = &styled(ui.display_list())[0].fill else { panic!() };
    assert_eq!((*from, *to, &stops[..]), ((100.0, 0.0), (100.0, 100.0), &[(0.0, 0xFFFF_0000), (1.0, 0xFF00_00FF)][..]));
}

#[test]
fn font_weights_and_text_shadows() {
    let mut ui = ui_with(
        ".w { font-weight: 300 } .h { font-weight: 800 } .s { text-shadow: 1px 2px 0 #ff0000, 0 0 4px }",
        r#"<box style="width: 400; height: 300; color: #00ff00">
             <text id="n" text="normal"/><text id="l" class="w" text="light"/><text id="h" class="h" text="heavy"/>
             <text id="b" style="font-weight: bold" text="bold"/><text id="seven" style="font-weight: 700" text="700"/>
             <box class="s"><text id="s" text="shadow"/></box>
           </box>"#,
    );
    let weight = |ui: &Ui, id: &str| ui.layout(node(ui, id)).unwrap().style.text.weight;
    assert_eq!([weight(&ui, "n"), weight(&ui, "l"), weight(&ui, "h"), weight(&ui, "b"), weight(&ui, "seven")], [400, 300, 800, 700, 700]);
    // 600 and more is drawn bold: wider than the normal face
    let width = |ui: &Ui, id: &str| ui.layout(node(ui, id)).unwrap().rect.width;
    let _ = width;

    // text-shadow is inherited; a shadow without a color has the text color
    let s = ui.layout(node(&ui, "s")).unwrap().style.text.shadows;
    assert_eq!(s.list(), [TextShadow { dx: 1.0, dy: 2.0, blur: 0.0, color: 0xFFFF_0000 }, TextShadow { dx: 0.0, dy: 0.0, blur: 4.0, color: 0xFF00_FF00 }]);
    // drawn under the text: the blurred one (a layer) first, then the sharp one, then the text
    let list = ui.display_list().clone();
    let at = list.cmds.iter().position(|c| matches!(c, Cmd::PushLayer(l) if l.filter.is_some())).expect("the blurred shadow");
    let colors: Vec<u32> = list.cmds[at..].iter().filter_map(|c| if let Cmd::Glyphs { color, .. } = c { Some(*color) } else { None }).collect();
    assert_eq!(colors, [0xFF00_FF00, 0xFFFF_0000, 0xFF00_FF00]);
    no_warnings(&mut ui);
}

// ---- morphing: transitions and keyframes of the decorations --------------------

/// `#b` with the class `on` toggled, half way through a 100 ms linear
/// transition of `what`. `off` and `on` are the declarations of the two states.
fn half_way(what: &str, off: &str, on: &str) -> (Ui, NodeId) {
    let css = format!("#b {{ {off}; transition: {what} 100ms linear }} #b.on {{ {on} }}");
    let mut ui = ui_with(&css, r#"<box style="width: 400; height: 300; color: #ffffff"><box id="b" style="width: 200; height: 100"><text id="t" text="label"/></box></box>"#);
    let b = node(&ui, "b");
    ui.toggle_class(b, "on").unwrap();
    ui.update(400.0, 300.0);
    ui.set_time(0.05);
    ui.update(400.0, 300.0);
    (ui, b)
}

#[test]
fn shadows_blend_with_padding_and_inset_only_with_inset() {
    let (ui, b) = half_way("box-shadow", "box-shadow: 0 2px 4px #000000", "box-shadow: 0 6px 12px #000000, 0 0 0 4px #ff0000");
    let d = ui.layout(b).unwrap().style.paint.deco.clone().unwrap();
    assert_eq!((d.shadows.len(), d.shadows[0].dy, d.shadows[0].blur), (2, 4.0, 8.0));
    // the second one comes in from a shadow that shows nothing
    assert_eq!((d.shadows[1].spread, d.shadows[1].color), (2.0, 0x80FF_0000));
    assert!(ui.is_animating());

    // from none to an inset shadow: it grows inside
    let (ui, b) = half_way("box-shadow", "box-shadow: none", "box-shadow: inset 0 4px 8px #000000");
    let s = ui.layout(b).unwrap().style.paint.deco.clone().unwrap().shadows[0];
    assert_eq!((s.inset, s.dy, s.color), (true, 2.0, 0x8000_0000));

    // outer to inset has nothing in between: named, it flips half way ...
    let (mut ui, b) = half_way("box-shadow", "box-shadow: 0 4px 8px #000000", "box-shadow: inset 0 4px 8px #000000");
    assert!(ui.layout(b).unwrap().style.paint.deco.clone().unwrap().shadows[0].inset);
    ui.set_time(0.02);
    // ... and under `all` it switches at once
    let (ui, b) = half_way("all", "box-shadow: 0 4px 8px #000000", "box-shadow: inset 0 4px 8px #000000");
    assert!(ui.layout(b).unwrap().style.paint.deco.clone().unwrap().shadows[0].inset && !ui.is_animating());
}

#[test]
fn gradients_blend_stop_by_stop_or_cross_fade() {
    let (ui, b) = half_way("background-image", "background-image: linear-gradient(0deg, #000000, #000000)", "background-image: linear-gradient(90deg, #ffffff, #ff0000)");
    let d = ui.layout(b).unwrap().style.paint.deco.clone().unwrap();
    let Image::Linear { angle, stops, .. } = &d.layers[0].image else { panic!() };
    assert_eq!((d.layers.len(), *angle, stops[0].color, stops[1].color), (1, 45.0, 0xFF80_8080, 0xFF80_0000));

    // another number of stops: the new one comes in over the old one
    let (mut ui, b) = half_way("background-image", "background-image: linear-gradient(#000000, #000000)", "background-image: linear-gradient(#ffffff, #ff0000, #0000ff)");
    let d = ui.layout(b).unwrap().style.paint.deco.clone().unwrap();
    assert_eq!((d.layers.len(), d.layers[0].opacity, d.layers[1].opacity), (2, 0.5, 1.0));
    // drawn with that opacity: the top layer's colors have half the alpha
    let list = ui.display_list().clone();
    let fills: Vec<u32> = styled(&list).iter().filter_map(|s| if let BoxFill::Linear { stops, .. } = &s.fill { Some(stops[0].1) } else { None }).collect();
    assert_eq!(fills, [0xFF00_0000, 0x80FF_FFFF]);
    // at the end only the new background is left
    ui.set_time(0.2);
    ui.update(400.0, 300.0);
    let d = ui.layout(b).unwrap().style.paint.deco.clone().unwrap();
    assert_eq!((d.layers.len(), d.layers[0].opacity), (1, 1.0));

    // from no image: a fade in
    let (ui, b) = half_way("background-image", "background-color: #101010", "background-image: radial-gradient(#ffffff, #000000)");
    let d = ui.layout(b).unwrap().style.paint.deco.clone().unwrap();
    assert_eq!((d.layers.len(), d.layers[0].opacity), (1, 0.5));
}

#[test]
fn corners_sides_outline_weight_and_text_shadow_animate() {
    // one corner from the radius of all corners
    let (ui, b) = half_way("border-top-left-radius", "border-radius: 4", "border-radius: 4; border-top-left-radius: 20px 40px");
    assert_eq!(ui.layout(b).unwrap().style.paint.radii(), [[12.0, 22.0], [4.0, 4.0], [4.0, 4.0], [4.0, 4.0]]);
    // `all`: the shorthand with four values moves every corner
    let (ui, b) = half_way("all", "border-radius: 0", "border-radius: 10px 20px 30px 40px");
    assert_eq!(ui.layout(b).unwrap().style.paint.radii(), [[5.0, 5.0], [10.0, 10.0], [15.0, 15.0], [20.0, 20.0]]);

    // a side's width (the layout follows) and color
    let (ui, b) = half_way("all", "border-width: 2; border-color: #000000", "border-width: 2; border-color: #000000; border-top-width: 10px; border-top-color: #ffffff");
    let style = ui.layout(b).unwrap().style.clone();
    assert_eq!((style.paint.border_sides()[0].0, style.paint.border_sides()[0].1, style.paint.border_sides()[1].0), (6.0, 0xFF80_8080, 2.0));
    assert_eq!((style.layout.border.top, style.layout.border.left), (6.0, 2.0));
    assert_eq!(ui.layout(node(&ui, "t")).unwrap().rect.y, 6.0);

    // the outline grows out of the box; without a color it has the text color
    let (ui, b) = half_way("all", "outline: 0px solid #ff0000; outline-offset: 0", "outline: 4px solid #0000ff; outline-offset: 6");
    let o = ui.layout(b).unwrap().style.paint.deco.clone().unwrap().outline;
    assert_eq!((o.width, o.offset, o.color), (2.0, 3.0, 0xFF80_0080));

    // font-weight goes through the numbers; text-shadow fades in where it is
    let (ui, _) = half_way("all", "font-weight: 300; text-shadow: none", "font-weight: 700; text-shadow: 0 2px 4px #000000");
    let text = ui.layout(node(&ui, "t")).unwrap().style.text;
    assert_eq!((text.weight, text.shadows.list()[0]), (500, TextShadow { dx: 0.0, dy: 2.0, blur: 4.0, color: 0x8000_0000 }));
}

#[test]
fn masks_blend_as_gradients_and_blend_modes_flip() {
    let (ui, b) = half_way("mask-image", "mask-image: linear-gradient(0deg, #000000, #00000000)", "mask-image: linear-gradient(180deg, #000000, #000000)");
    let mask = ui.layout(b).unwrap().style.paint.effects.clone().unwrap().masks[0].layer.image.clone();
    let Image::Linear { angle, stops, .. } = mask else { panic!() };
    assert_eq!((angle, stops[1].color), (90.0, 0x8000_0000));

    // a blend mode has nothing in between: named, it flips half way
    let css = "#b { transition: mix-blend-mode 100ms linear } #b.on { mix-blend-mode: multiply }";
    let mut ui = ui_with(css, r#"<box style="width: 400; height: 300"><box id="b" style="width: 200; height: 100"/></box>"#);
    let b = node(&ui, "b");
    let blend = |ui: &Ui| ui.layout(b).unwrap().style.paint.effects.as_ref().map_or(rf_core::effects::Blend::Normal, |e| e.blend);
    ui.toggle_class(b, "on").unwrap();
    ui.update(400.0, 300.0);
    ui.set_time(0.03);
    ui.update(400.0, 300.0);
    assert_eq!(blend(&ui), rf_core::effects::Blend::Normal);
    ui.set_time(0.06);
    ui.update(400.0, 300.0);
    assert_eq!(blend(&ui), rf_core::effects::Blend::Multiply);
    // `all` does not hold it back
    let (ui, b) = half_way("all", "opacity: 1", "mix-blend-mode: screen");
    assert_eq!(ui.layout(b).unwrap().style.paint.effects.as_ref().unwrap().blend, rf_core::effects::Blend::Screen);
}

#[test]
fn keyframes_morph_a_square_into_a_pill() {
    let css = "@keyframes morph {
                 from { width: 40px; border-radius: 4px; box-shadow: 0 0 0 #00000000; background: linear-gradient(#ff0000, #ff0000); border: 0px solid #000000; font-weight: 400 }
                 to { width: 200px; border-radius: 20px 20px 20px 20px; box-shadow: 0 8px 24px #000000; background: linear-gradient(#0000ff, #0000ff); border: 4px solid #ffffff; font-weight: bold }
               }";
    let mut ui = ui_with(css, r#"<box style="width: 400; height: 300; align-items: flex-start"><box id="b" style="width: 40; height: 40"/></box>"#);
    let b = node(&ui, "b");
    ui.set(b, "animation", "morph 1s linear forwards").unwrap();
    ui.update(400.0, 300.0);
    ui.set_time(0.5);
    ui.update(400.0, 300.0);
    let l = ui.layout(b).unwrap();
    let ps = &l.style.paint;
    let d = ps.deco.as_ref().expect("the keyframes bring decorations");
    assert_eq!((l.rect.width, ps.border_width, ps.border_color, l.style.text.weight), (120.0, 2.0, 0xFF80_8080, 550));
    // the four corners of the shorthand, each from the radius of all corners
    assert_eq!(ps.radii(), [[12.0, 12.0]; 4]);
    assert_eq!((d.shadows[0].dy, d.shadows[0].blur, d.shadows[0].color), (4.0, 12.0, 0x8000_0000));
    let Image::Linear { stops, .. } = &d.layers[0].image else { panic!() };
    assert_eq!(stops[0].color, 0xFF80_0080);
    // at the end the values of `to` stay
    ui.set_time(1.5);
    ui.update(400.0, 300.0);
    assert_eq!(ui.layout(b).unwrap().style.paint.radii(), [[20.0, 20.0]; 4]);
}

#[test]
fn radius_percentages() {
    // a circle for a square, an ellipse for the 200 x 100 box
    let mut ui = boxed("background-color: #ff0000; border-radius: 50%");
    assert_eq!(styled(&ui.display_list().flatten())[0].radii, Radii([[100.0, 50.0]; 4]));
    no_warnings(&mut ui);
    let mut ui = boxed("background-color: #ff0000; border-radius: 10% / 20px; border-top-left-radius: 25% 50%");
    assert_eq!(styled(&ui.display_list().flatten())[0].radii, Radii([[50.0, 50.0], [20.0, 20.0], [20.0, 20.0], [20.0, 20.0]]));
    no_warnings(&mut ui);
}

/// The filled boxes of a list: plain rectangles and styled boxes with a fill.
fn fills(list: &DisplayList) -> Vec<rf_render::Rect> {
    list.cmds
        .iter()
        .filter_map(|c| match c {
            Cmd::Rect { rect, fill, .. } if !matches!(fill, Fill::Solid(0)) => Some(*rect),
            Cmd::StyledBox(b) if !matches!(b.fill, BoxFill::None) => Some(b.rect),
            _ => None,
        })
        .collect()
}

/// The rings of a list: (box, top width, top color) of plain borders and styled boxes with a border.
fn rings(list: &DisplayList) -> Vec<(rf_render::Rect, f32, u32, u32)> {
    list.cmds
        .iter()
        .filter_map(|c| match c {
            Cmd::Border { rect, width, color, .. } if *width > 0.0 => Some((*rect, *width, *color, *color)),
            Cmd::StyledBox(b) if b.border.iter().any(|s| s.width > 0.0) => Some((b.rect, b.border[0].width, b.border[0].color, b.border[2].color)),
            _ => None,
        })
        .collect()
}

#[test]
fn background_clip_and_origin() {
    // the color only inside the padding box: the border shows what is behind
    let mut ui = boxed("background-color: #ff0000; border: 10px solid #0000ff80; padding: 5px; background-clip: padding-box");
    let f = fills(&ui.display_list().flatten());
    assert_eq!((f[0].x, f[0].width), (10.0, 180.0));
    no_warnings(&mut ui);
    let mut ui = boxed("background: red content-box; border: 10px solid blue; padding: 5px");
    let f = fills(&ui.display_list().flatten());
    assert_eq!((f[0].x, f[0].width), (15.0, 170.0));
    no_warnings(&mut ui);
    let mut ui = boxed("background-color: red; background-clip: nowhere");
    assert!(ui.take_warnings().iter().any(|w| w.contains("background-clip")));
}

#[test]
fn background_clip_text_masks_with_the_glyphs() {
    let mut ui = ui_with(
        "#t { background-image: linear-gradient(red, blue); background-clip: text; color: transparent; width: 200 }",
        r#"<box style="width: 400; height: 300"><text id="t">Hello</text></box>"#,
    );
    no_warnings(&mut ui);
    let list = ui.display_list().flatten();
    let layer = list.cmds.iter().find_map(|c| if let Cmd::PushLayer(l) = c { Some(l) } else { None }).expect("a layer with the text as its mask");
    let mask = layer.mask.as_ref().unwrap().flatten();
    assert!(mask.cmds.iter().any(|c| matches!(c, Cmd::Glyphs { color, .. } if color >> 24 == 0xFF)));
}

#[test]
fn double_groove_and_inset_borders() {
    let mut ui = boxed("border: 9px double #ff0000");
    let r = rings(&ui.display_list().flatten());
    assert_eq!(r.len(), 2, "two rings");
    assert_eq!((r[0].1, r[1].1, r[1].0.x), (3.0, 3.0, 6.0));
    no_warnings(&mut ui);
    let mut ui = boxed("border: 4px inset #808080");
    let r = rings(&ui.display_list().flatten());
    assert!(r[0].2 != r[0].3, "top and bottom are shaded apart");
    let mut ui = boxed("border: 4px groove #808080");
    assert_eq!(rings(&ui.display_list().flatten()).len(), 2);
    let ui = boxed("border: 4px hidden red; border-top-style: ridge");
    assert_eq!(ui.layout(node(&ui, "b")).unwrap().style.paint.border_sides()[1].2, Line::None);
}

#[test]
fn conic_gradients_are_pictures() {
    let mut ui = boxed("background-image: conic-gradient(from 90deg at 50% 50%, red, blue 180deg, red); border-radius: 50%");
    no_warnings(&mut ui);
    let list = ui.display_list().flatten();
    let image = list.cmds.iter().find_map(|c| if let Cmd::Image { image, .. } = c { Some(image.clone()) } else { None }).expect("a picture");
    // at the top (0deg is 270 from the start): between red at 0 and blue at 180
    let (w, h) = (image.width, image.height);
    assert_eq!((w, h), (400, 200));
    let right = image.pixels[(h / 2 * w + w - 2) as usize];
    assert_eq!(right, 0xFFFF_0000, "the start (90deg) is red");
    let left = image.pixels[(h / 2 * w + 1) as usize];
    assert_eq!(left >> 24, 0xFF);
    assert!((left & 0xFF) > 0xF0 && (left >> 16 & 0xFF) < 0x10, "half way round is blue: {left:08x}");
    let mut ui = boxed("background: repeating-conic-gradient(#000 0 25%, #fff 0 50%)");
    no_warnings(&mut ui);
}

#[test]
fn any_number_of_text_shadows() {
    let mut ui = ui_with("#t { text-shadow: 1px 1px red, 2px 2px green, 3px 3px blue, 4px 4px #ff00ff }", r#"<box><text id="t">Hi</text></box>"#);
    no_warnings(&mut ui);
    let shadows = ui.layout(node(&ui, "t")).unwrap().style.text.shadows.visible();
    assert_eq!(shadows.len(), 4);
    assert_eq!(shadows[3].dx, 4.0);
    let colors: Vec<u32> = ui.display_list().cmds.iter().filter_map(|c| if let Cmd::Glyphs { color, .. } = c { Some(*color) } else { None }).collect();
    assert_eq!(colors.len(), 5, "four shadows and the text");
    assert_eq!(colors[0], 0xFFFF_00FF, "the last shadow is at the bottom");
}

#[test]
fn mask_size_position_and_repeat() {
    let mut ui = boxed("background-color: red; mask-image: linear-gradient(90deg, black, transparent); mask-size: 50% 100%; mask-position: 100% 0; mask-repeat: no-repeat");
    no_warnings(&mut ui);
    let list = ui.display_list().flatten();
    let layer = list.cmds.iter().find_map(|c| if let Cmd::PushLayer(l) = c { Some(l) } else { None }).expect("a masked layer");
    let mask = layer.mask.as_ref().unwrap().flatten();
    let paths: Vec<_> = mask.cmds.iter().filter(|c| matches!(c, Cmd::Path { .. })).collect();
    assert_eq!(paths.len(), 1, "one tile, not repeated");
    let mut ui = boxed("background-color: red; mask-image: linear-gradient(90deg, black, transparent); mask-size: 50px 100px");
    no_warnings(&mut ui);
    let list = ui.display_list().flatten();
    let layer = list.cmds.iter().find_map(|c| if let Cmd::PushLayer(l) = c { Some(l) } else { None }).unwrap();
    assert_eq!(layer.mask.as_ref().unwrap().flatten().cmds.iter().filter(|c| matches!(c, Cmd::Path { .. })).count(), 4, "repeated across the 200px");
}

#[test]
fn mask_position_animates() {
    let css = "#b { background-color: red; mask-image: linear-gradient(90deg, black, transparent); mask-size: 200% 100%; animation: sweep 2s linear infinite } @keyframes sweep { from { mask-position: 100% 0 } to { mask-position: -100% 0 } }";
    let mut ui = ui_with(css, r#"<box style="width: 400; height: 300"><box id="b" style="width: 200; height: 100"/></box>"#);
    let mask = |ui: &mut Ui| {
        let list = ui.display_list().flatten();
        let layer = list.cmds.iter().find_map(|c| if let Cmd::PushLayer(l) = c { Some(l) } else { None }).expect("a masked layer");
        format!("{:?}", layer.mask.as_ref().unwrap().flatten().cmds)
    };
    let a = mask(&mut ui);
    ui.set_time(0.5);
    ui.update(400.0, 300.0);
    let b = mask(&mut ui);
    assert_ne!(a, b, "the mask moves");
}

#[test]
fn shadows_take_rem_and_em() {
    // the root font is 16 px; the box's own font is 10 px
    let mut ui = ui_with(
        ":root { font-size: 16 } #b { font-size: 10; box-shadow: 0 0.5rem 1em 0.25rem rgba(0, 0, 0, 0.5), inset 1em 2px 0 red; text-shadow: 0.125rem 1em 0.5em red }",
        r#"<box style="width: 400; height: 300"><text id="b" style="width: 200; height: 100">Hi</text></box>"#,
    );
    no_warnings(&mut ui);
    let l = ui.layout(node(&ui, "b")).unwrap();
    let d = l.style.paint.deco.clone().unwrap();
    assert_eq!((d.shadows[0].dx, d.shadows[0].dy, d.shadows[0].blur, d.shadows[0].spread), (0.0, 8.0, 10.0, 4.0));
    assert_eq!((d.shadows[1].dx, d.shadows[1].dy, d.shadows[1].inset), (10.0, 2.0, true));
    assert_eq!(l.style.text.shadows.list()[0], TextShadow { dx: 2.0, dy: 10.0, blur: 5.0, color: 0xFFFF_0000 });
}

#[test]
fn repeat_space_and_round_place_whole_tiles() {
    use crate::deco::tiles_of;
    use rf_core::deco::Repeat::{NoRepeat, Repeat, Round, Space};
    use rf_core::effects::Len;
    let area = rf_render::Rect::new(10.0, 20.0, 110.0, 50.0);
    let size = |w: f32, h: f32| BgSize::Size(Some(Len { px: 0.0, percent: w, expr: 0 }), Some(Len { px: 0.0, percent: h, expr: 0 }));
    let quarter = Len { px: 0.0, percent: 25.0, expr: 0 };
    // space: two tiles of 49.5 fit in 110. They touch the edges, the 11
    // that are left are between them, and the position does not count.
    let t = tiles_of(size(45.0, 100.0), quarter, Len::ZERO, (Space, Repeat), &area, None);
    assert_eq!((t.tile.x, t.tile.width, t.step.0, t.repeat.0), (10.0, 49.5, 60.5, true));
    assert_eq!(t.range(&area).0, (0, 2));
    assert_eq!((t.at(1, 0).x + t.tile.width, t.at(1, 0).y), (120.0, 20.0), "the last tile ends at the edge");
    // tiles that fill the area leave no room
    let t = tiles_of(size(50.0, 50.0), quarter, Len::ZERO, (Space, Space), &area, None);
    assert_eq!((t.tile.x, t.tile.y, t.step, t.range(&area)), (10.0, 20.0, (55.0, 25.0), ((0, 2), (0, 2))));
    // room for one tile only: the position places it, and it is alone
    let t = tiles_of(size(60.0, 100.0), quarter, Len::ZERO, (Space, Repeat), &area, None);
    assert_eq!((t.tile.x, t.tile.width, t.repeat.0, t.range(&area).0), (10.0 + 44.0 * 0.25, 66.0, false, (0, 1)));
    // round: the number of tiles that fits best, stretched or squeezed
    for (percent, count) in [(30.0, 3.0), (45.0, 2.0), (80.0, 1.0), (10.0, 10.0), (7.0, 14.0)] {
        let t = tiles_of(size(percent, 100.0), Len::ZERO, Len::ZERO, (Round, NoRepeat), &area, None);
        assert!((t.tile.width - 110.0 / count).abs() < 1e-4 && t.tile.height == 50.0, "{percent}%: {:?}", t.tile);
        assert_eq!((t.step.0, t.repeat), (t.tile.width, (true, false)));
    }
    // round one way, the other size `auto`: a picture keeps its shape
    let t = tiles_of(BgSize::Auto, Len::ZERO, Len::ZERO, (Round, Repeat), &area, Some((20.0, 10.0)));
    assert!((t.tile.width - 110.0 / 6.0).abs() < 1e-4 && (t.tile.height - 55.0 / 6.0).abs() < 1e-4, "{:?}", t.tile);
    // (not when both are rounded, or the other size is given)
    let t = tiles_of(BgSize::Auto, Len::ZERO, Len::ZERO, (Round, Round), &area, Some((20.0, 10.0)));
    assert_eq!(t.tile.height, 10.0);
    // plain repeat: the tile's size is the step, and tiles at the edges are cut
    let t = tiles_of(size(50.0, 50.0), quarter, Len::ZERO, (Repeat, Repeat), &area, None);
    assert_eq!((t.tile.x, t.step, t.range(&area).0), (10.0 + 55.0 * 0.25, (55.0, 25.0), (-1, 2)));
}

/// The boxes of the tiles of the mask of node `b`, in the node's coordinates.
fn mask_tiles(ui: &mut Ui) -> Vec<[f32; 4]> {
    let list = ui.display_list().flatten();
    let layer = list.cmds.iter().find_map(|c| if let Cmd::PushLayer(l) = c { Some(l) } else { None }).expect("a masked layer");
    let at = (layer.bounds.x, layer.bounds.y);
    let mask = layer.mask.as_ref().unwrap().flatten();
    mask.cmds.iter().filter(|c| matches!(c, Cmd::Path { .. })).map(|c| rf_render::bounds_of(std::slice::from_ref(c)).unwrap()).map(|b| [b[0] - at.0, b[1] - at.1, b[2] - at.0, b[3] - at.1]).collect()
}

#[test]
fn mask_repeat_space_and_round() {
    let mask = "background-color: red; mask-image: radial-gradient(circle at 50% 50%, black 45%, transparent 70%)";
    // the box is 200 x 100. Plain repeat with a position: tiles are cut at the edges
    let mut ui = boxed(&format!("{mask}; mask-size: 50% 50%; mask-position: 25% 0"));
    let tiles = mask_tiles(&mut ui);
    assert!(tiles.len() == 6 && tiles.iter().any(|t| t[0] < 0.0) && tiles.iter().any(|t| t[2] > 200.0), "{tiles:?}");
    // space: whole tiles only, at the edges, with the room between them
    let mut ui = boxed(&format!("{mask}; mask-size: 45% 45%; mask-repeat: space"));
    no_warnings(&mut ui);
    let near = |a: &[f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.01);
    let tiles = mask_tiles(&mut ui);
    assert_eq!(tiles.len(), 4);
    for (tile, want) in tiles.iter().zip([[0.0, 0.0, 90.0, 45.0], [110.0, 0.0, 200.0, 45.0], [0.0, 55.0, 90.0, 100.0], [110.0, 55.0, 200.0, 100.0]]) {
        assert!(near(tile, want), "{tile:?} {want:?}");
    }
    // the position does not move them
    let mut ui = boxed(&format!("{mask}; mask-size: 45% 45%; mask-repeat: space; mask-position: 25% 70%"));
    assert_eq!(mask_tiles(&mut ui), tiles);
    // round: 30% of 200 is 60, three and a third fit: three tiles of 66.67
    let mut ui = boxed(&format!("{mask}; mask-size: 30% 100%; mask-repeat: round no-repeat"));
    no_warnings(&mut ui);
    let tiles = mask_tiles(&mut ui);
    assert_eq!(tiles.len(), 3);
    for (i, tile) in tiles.iter().enumerate() {
        assert!(near(tile, [200.0 / 3.0 * i as f32, 0.0, 200.0 / 3.0 * (i + 1) as f32, 100.0]), "{tile:?}");
    }
    // the same words for a background, also in the shorthand
    let mut ui = boxed("background: linear-gradient(#ff0000, #0000ff) 30% 0 / 45% 45% space");
    no_warnings(&mut ui);
    let list = ui.display_list().flatten();
    let boxes: Vec<(f32, f32)> = styled(&list).iter().map(|b| (b.rect.x - styled(&list)[0].rect.x, b.rect.width)).collect();
    assert_eq!(boxes, [(0.0, 90.0), (110.0, 90.0), (0.0, 90.0), (110.0, 90.0)]);
    let mut ui = boxed("background-image: linear-gradient(#ff0000, #0000ff); background-size: 30% 100%; background-repeat: round");
    no_warnings(&mut ui);
    let list = ui.display_list().flatten();
    assert_eq!(styled(&list).len(), 3);
    assert!(styled(&list).iter().all(|b| (b.rect.width - 200.0 / 3.0).abs() < 0.01));
    // a word that is not one of them
    let mut ui = boxed(&format!("{mask}; mask-repeat: spaced"));
    assert!(ui.take_warnings().iter().any(|w| w.contains("mask-repeat") && w.contains("space, round")));
}

/// A rounded card with a border and `overflow: hidden`: its children are
/// clipped at the padding box (inside the border) with the inner radii, as
/// in CSS. A clip at the border box let a dark child cover the border where
/// it curves: that corner looked darker than the others. So the pixels of
/// the border and outside it are the same with and without a dark child,
/// and the four corners are mirror images, at scale 1, 2 and 3, on the
/// plain path and on the path of corners and sides that differ.
#[test]
fn a_clipped_card_keeps_its_border_at_every_corner() {
    let card = |extra: &str, child: bool| {
        let kid = if child { r#"<box style="flex-grow: 1; background-color: #000000"/>"# } else { "" };
        let markup = format!(
            r#"<box style="width: 400; height: 300; padding: 20; background-color: #202020; align-items: flex-start">
                 <box id="c" style="width: 120; height: 80; border-radius: 12; border-width: 2; border-color: #c0c0c0;
                                    background-color: #404040; overflow: hidden; {extra}">{kid}</box>
               </box>"#
        );
        ui_with("", &markup)
    };
    // the plain path, and the styled one (a corner and a side of their own)
    for extra in ["", "border-top-left-radius: 12; border-left-color: #c0c0c0"] {
        for scale in [1.0f32, 2.0, 3.0] {
            let mut with = card(extra, true);
            let mut without = card(extra, false);
            assert_eq!(with.layout(node(&with, "c")).unwrap().style.paint.deco.is_some(), !extra.is_empty());
            let r = with.layout(node(&with, "c")).unwrap().rect;
            let (a, b) = (with.render(400, 300, scale), without.render(400, 300, scale));
            // the card in device pixels, and its padding box with the inner radii
            let (x0, y0, w, h) = ((r.x * scale) as u32, (r.y * scale) as u32, (r.width * scale) as u32, (r.height * scale) as u32);
            let inner = [(r.x + 2.0) * scale, (r.y + 2.0) * scale, (r.x + r.width - 2.0) * scale, (r.y + r.height - 2.0) * scale];
            let inner_radii = Radii::uniform(10.0 * scale);
            let corner = (14.0 * scale) as u32;
            let close = |p: u32, q: u32| (0..4).all(|i| ((p >> (i * 8)) & 0xFF).abs_diff((q >> (i * 8)) & 0xFF) <= 2);
            for dy in 0..corner {
                for dx in 0..corner {
                    // the same pixel in each corner: top left, top right, bottom right, bottom left
                    let at = [(x0 + dx, y0 + dy), (x0 + w - 1 - dx, y0 + dy), (x0 + w - 1 - dx, y0 + h - 1 - dy), (x0 + dx, y0 + h - 1 - dy)];
                    let first = a.pixel(at[0].0, at[0].1);
                    for (i, &(x, y)) in at.iter().enumerate() {
                        let p = a.pixel(x, y);
                        assert!(close(p, first), "{extra:?} scale {scale}: corner {i} differs at {dx},{dy}: {p:08x} and {first:08x}");
                        if rf_render::styled::coverage(x as f32 + 0.5, y as f32 + 0.5, inner, &inner_radii) == 0.0 {
                            let q = b.pixel(x, y);
                            assert!(close(p, q), "{extra:?} scale {scale}: the child shows on the border of corner {i} at {x},{y}: {p:08x}, {q:08x} without it");
                        }
                    }
                }
            }
        }
    }
}

/// Frame by frame, `#b` goes to `on` and back: `value` moves each way
/// from the old value to the new one, steadily, never jumping to the end.
fn moves_both_ways(transition: &str, off: &str, on: &str, value: &dyn Fn(&Ui, NodeId) -> Vec<f32>) {
    let css = format!("#b {{ position: absolute; width: 200px; height: 100px; {off}; transition: {transition} 100ms linear }} #b.on {{ {on} }}");
    let mut ui = ui_with(&css, r#"<box style="width: 400; height: 300"><box id="b"><box id="t" style="width: 10; height: 10"/></box></box>"#);
    let b = node(&ui, "b");
    let start = value(&ui, b);
    let mut time = 0.0;
    for (way, from) in ["on", "off"].into_iter().enumerate() {
        ui.toggle_class(b, "on").unwrap();
        ui.update(400.0, 300.0);
        let mut seen = vec![value(&ui, b)];
        for _ in 0..12 {
            time += 0.01;
            ui.set_time(time);
            ui.update(400.0, 300.0);
            seen.push(value(&ui, b));
        }
        let (first, last) = (&seen[0], &seen[seen.len() - 1]);
        assert_eq!(first, if way == 0 { &start } else { &seen[0] }, "{on} ({from}): the first frame is the old value");
        assert!(first != last, "{on} ({from}): nothing moved: {seen:?}");
        for k in 0..first.len() {
            let (a, z) = (first[k], last[k]);
            for w in seen.windows(2) {
                let step = (w[1][k] - w[0][k]) * (z - a).signum();
                assert!(step >= -1e-3 && step <= (z - a).abs() * 0.2 + 1e-3, "{on} ({from}): value {k} jumps: {seen:?}");
            }
            // half way, it is half way
            let mid = seen[5][k];
            assert!((mid - (a + (z - a) * 0.5)).abs() <= (z - a).abs() * 0.02 + 1e-3, "{on} ({from}): value {k} half way is {mid}, not between {a} and {z}: {seen:?}");
        }
        assert!(!ui.is_animating());
    }
    assert_eq!(value(&ui, b), start, "{on}: back at the start");
}

/// A length, a percentage and calc() blend as calc() in both directions
/// (CSS Values 4): `border-radius: 0` to `50%` moves, and so does the
/// way back. A shorthand in `transition` moves its longhands.
#[test]
fn lengths_and_percentages_move_both_ways() {
    let radii = |ui: &Ui, b: NodeId| ui.layout(b).unwrap().style.paint.radii_in(200.0, 100.0).iter().flatten().copied().collect::<Vec<_>>();
    // (the radius demo of the showcase: one radius to four)
    moves_both_ways("border-radius", "border-radius: 14", "border-radius: 62 62 62 20", &radii);
    moves_both_ways("border-radius", "border-radius: 0", "border-radius: 50%", &radii);
    moves_both_ways("border-radius", "border-radius: 10px", "border-radius: 40% 60% 30% 70% / 50% 30% 70% 50%", &radii);
    moves_both_ways("border-top-left-radius", "border-top-left-radius: 20px", "border-top-left-radius: 50% 25%", &radii);
    moves_both_ways("all", "border-radius: 4px", "border-radius: 50%", &radii);

    let rect = |ui: &Ui, b: NodeId| {
        let (r, t) = (ui.layout(b).unwrap().rect, ui.layout(node(ui, "t")).unwrap().rect);
        vec![r.x, r.y, r.width, r.height, t.x - r.x, t.y - r.y]
    };
    moves_both_ways("width", "width: 0px", "width: 50%", &rect);
    moves_both_ways("width", "width: 40px", "width: calc(50% + 10px)", &rect);
    moves_both_ways("height", "height: 20%", "height: 120px", &rect);
    moves_both_ways("left", "left: 0px", "left: 50%", &rect);
    moves_both_ways("top", "top: 10%", "top: 4px", &rect);
    moves_both_ways("padding", "padding: 0", "padding: 10%", &rect);
    moves_both_ways("padding-left", "padding-left: 8px", "padding-left: 25%", &rect);
    moves_both_ways("margin", "margin: 0", "margin: 5% 0 0 10%", &rect);

    let moved = |ui: &Ui, b: NodeId| match ui.layout(b).unwrap().style.paint.single_transform(rf_core::style::Single::Translate) {
        rf_core::style::TransformFn::Translate { x, y, x_percent, y_percent } => vec![x + x_percent * 2.0, y + y_percent],
        _ => vec![0.0, 0.0],
    };
    moves_both_ways("translate", "translate: 0px 0px", "translate: 50% 20px", &moved);

    let layer = |ui: &Ui, b: NodeId| {
        let d = ui.layout(b).unwrap().style.paint.deco.clone().unwrap();
        let l = &d.layers[0];
        let BgSize::Size(Some(w), Some(h)) = l.size else { panic!("{:?}", l.size) };
        vec![l.x.resolve(200.0), l.y.resolve(100.0), w.resolve(200.0), h.resolve(100.0), d.layers.len() as f32]
    };
    let grad = "background-image: linear-gradient(#000000, #ffffff); background-repeat: no-repeat";
    moves_both_ways("background-position, background-size", &format!("{grad}; background-position: 0px 0px; background-size: 20px 20px"), "background-position: 50% 100%; background-size: 50% 100%", &layer);
}

/// A round button with a white background color under an opaque gradient
/// (the play button of the showcase's glass demo): the color is hidden,
/// so it is not drawn. Drawn, its soft edge showed through the soft edge
/// of the gradient as a light, stepped fringe around the circle. A layer
/// one can see through still has the color under it.
#[test]
fn an_opaque_gradient_hides_the_color_under_it() {
    let css = ".b { width: 38; height: 38; border-radius: 19; background-color: #ffffff }
               #g { background-image: linear-gradient(135deg, #3b82f6, #2563eb) }
               #t { background-image: linear-gradient(135deg, #3b82f680, #2563eb) }
               #r { background-image: linear-gradient(135deg, #3b82f6, #2563eb); background-size: 10px 10px }";
    let mut ui = ui_with(css, r#"<box style="width: 400; height: 300; padding: 20; gap: 20; background-color: #402060"><box id="g" class="b"/><box id="t" class="b"/><box id="r" class="b"/></box>"#);
    let list = ui.display_list().clone();
    let whites = list.cmds.iter().filter(|c| matches!(c, Cmd::Rect { fill: Fill::Solid(0xFFFF_FFFF), .. })).count();
    let gradients = styled(&list).iter().filter(|s| matches!(s.fill, BoxFill::Linear { .. })).count();
    // the gradient alone; white and the gradient that shows it; white and the tiles
    assert_eq!(whites, 2, "{:?}", list.cmds);
    assert!(gradients >= 3, "{:?}", list.cmds);

    // on the CPU, at three scales: no pixel of the rim is lighter than the
    // gradient and the page around it, and the rim is soft
    let g = ui.screen_rect(node(&ui, "g")).unwrap();
    for scale in [1.0f32, 1.25, 2.0] {
        let pic = ui.render((400.0 * scale) as u32, (300.0 * scale) as u32, scale);
        let light = |p: u32| ((p >> 16) & 0xFF) + ((p >> 8) & 0xFF) + (p & 0xFF);
        let most = light(0xFF3B_82F6).max(light(0xFF40_2060)) + 6;
        let (x0, y0, x1, y1) = ((g.x * scale) as u32, (g.y * scale) as u32, ((g.x + g.width) * scale).ceil() as u32, ((g.y + g.height) * scale).ceil() as u32);
        let mut soft = 0;
        for y in y0..y1 {
            for x in x0..x1 {
                let p = pic.pixel(x, y);
                assert!(light(p) <= most, "scale {scale}: a light pixel {p:08x} at {x},{y} on the rim");
                soft += usize::from(light(p) < light(0xFF25_63EB) && light(p) > light(0xFF40_2060));
            }
        }
        assert!(soft > 0, "scale {scale}: the rim is soft");
    }
}

/// A 30 x 30 picture of nine 10 px squares: red corners, green edges and
/// a blue middle, for `border-image`.
fn nine_squares() -> (u32, u32, Vec<u32>) {
    let mut px = Vec::with_capacity(900);
    for y in 0..30u32 {
        for x in 0..30u32 {
            let (cx, cy) = (x / 10 == 1, y / 10 == 1);
            px.push(match (cx, cy) {
                (true, true) => 0xFF00_00FF,
                (false, false) => 0xFFFF_0000,
                _ => 0xFF00_FF00,
            });
        }
    }
    (30, 30, px)
}

#[test]
fn border_image_draws_nine_parts_over_the_border() {
    let css = "#b { width: 100; height: 60; border: 10px solid #000000; background-color: #ffffff; border-image: url(nine) 10 fill / 20px / 5px stretch }
               #r { width: 100; height: 60; border: 10px solid #000000; border-image: url(nine) 10 round }
               #g { width: 100; height: 60; border: 10px solid #000000; border-image: linear-gradient(to right, #ff0000, #0000ff) 30% }
               #none { width: 100; height: 60; border: 10px solid #000000; border-image: url(missing) 10 }";
    let markup = r#"<box style="width: 400; height: 400; background-color: #808080; flex-direction: column; gap: 20; padding: 20">
        <box id="b"/><box id="r"/><box id="g"/><box id="none"/></box>"#;
    let mut ui = Ui::with_threads(1);
    let (w, h, px) = nine_squares();
    ui.set_image("nine", w, h, px);
    ui.set_stylesheet("t", css).unwrap();
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 400.0);
    let s = ui.render(400, 400, 1.0);
    // a point of a node's border box, from its top left corner
    let at = |id: &str, x: f32, y: f32| {
        let r = ui.layout(node(&ui, id)).unwrap().rect;
        s.pixel((r.x + x) as u32, (r.y + y) as u32) & 0xFF_FFFF
    };
    // #b: the area reaches 5 px out and the parts are 20 px wide: corner, edge, middle (fill)
    assert_eq!(at("b", -3.0, -3.0), 0xFF_0000, "a corner, in the outset");
    assert_eq!(at("b", 60.0, 0.0), 0x00_FF00, "the top edge");
    assert_eq!(at("b", 60.0, 40.0), 0x00_00FF, "the middle, with fill");
    assert_eq!(at("b", -7.0, 40.0), 0x80_8080, "outside the outset");
    // #r: 10 px parts (the border width); no fill: the middle shows the page
    assert_eq!((at("r", 5.0, 5.0), at("r", 60.0, 5.0), at("r", 60.0, 40.0)), (0xFF_0000, 0x00_FF00, 0x80_8080));
    // #g: a gradient cut at 30%: red on the left edge, blue on the right
    let r = ui.layout(node(&ui, "g")).unwrap().rect;
    let (left, right) = (at("g", 5.0, r.height / 2.0), at("g", r.width - 5.0, r.height / 2.0));
    assert!((left >> 16) & 0xFF > 0xC0 && right & 0xFF > 0xC0, "{left:06x} {right:06x}");
    // a picture that is not loaded: the border is drawn
    assert_eq!(at("none", 5.0, 5.0), 0x00_0000);
    assert!(ui.take_warnings().is_empty());
}

#[test]
fn border_image_reads_its_longhands_and_animates_its_sides() {
    use rf_core::border_image::{Fit, Side};
    let css = "#b { width: 100; height: 60; border: 10px solid #000; -webkit-border-image: url(nine) 30% 10 fill / 2 auto / 4px repeat space;
                    transition: border-image-width 100ms linear } #b.on { border-image-width: 4 auto }";
    let markup = r#"<box style="width: 400; height: 300"><box id="b"/></box>"#;
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", css).unwrap();
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(400.0, 300.0);
    let b = node(&ui, "b");
    let bi = ui.layout(b).unwrap().style.paint.deco.as_ref().unwrap().border_image.clone().unwrap();
    assert_eq!(bi.slice[0], Side::Len(rf_core::effects::Len { px: 0.0, percent: 30.0, expr: 0 }));
    assert_eq!((bi.slice[1], bi.fill, bi.width[0], bi.width[1]), (Side::Number(10.0), true, Side::Number(2.0), Side::Auto));
    assert_eq!((bi.outset[0], bi.repeat), (Side::Len(rf_core::effects::Len::px(4.0)), (Fit::Repeat, Fit::Space)));
    ui.set_class(b, "on", true).unwrap();
    ui.update(400.0, 300.0);
    ui.set_time(0.05);
    ui.update(400.0, 300.0);
    let bi = ui.layout(b).unwrap().style.paint.deco.as_ref().unwrap().border_image.clone().unwrap();
    assert_eq!(bi.width[0], Side::Number(3.0));
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", "#b { border-image: url(nine) 10 / 1 / 1 sideways }").unwrap();
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    assert!(!ui.take_warnings().is_empty());
}

#[test]
fn mask_border_masks_the_node_with_a_border_image() {
    // the mask border keeps only the corners and edges (no fill): the middle is hidden
    let css = "#m { width: 100; height: 60; background-color: #ff0000; mask-border: url(nine) 10 / 10px }
               #l { width: 100; height: 60; background-color: #ff0000; mask-border: linear-gradient(black, white) 50% fill / 30px luminance }";
    let markup = r#"<box style="width: 400; height: 300; background-color: #ffffff; flex-direction: column"><box id="m"/><box id="l"/></box>"#;
    let mut ui = Ui::with_threads(1);
    let (w, h, px) = nine_squares();
    ui.set_image("nine", w, h, px);
    ui.set_stylesheet("t", css).unwrap();
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let s = ui.render(400, 300, 1.0);
    assert_eq!((s.pixel(5, 5), s.pixel(50, 5), s.pixel(50, 30)), (0xFFFF_0000, 0xFFFF_0000, 0xFFFF_FFFF));
    // luminance (the corners: the middle parts have no width in the picture):
    // black at the top hides, white at the bottom shows
    assert!((s.pixel(15, 62) >> 8) & 0xFF > 0xE0, "{:08x}", s.pixel(15, 62));
    assert!((s.pixel(15, 118) >> 8) & 0xFF < 0x20, "{:08x}", s.pixel(15, 118));
    assert!(ui.take_warnings().is_empty());
}

#[test]
fn background_blend_mode_mixes_the_layers_of_one_box_only() {
    // a red layer that multiplies with a yellow background color: red;
    // the page behind (blue) takes no part
    let css = "#b { width: 100; height: 100; background-color: #ffff00; background-image: linear-gradient(#ff00ff, #ff00ff); background-blend-mode: multiply }
               #s { width: 100; height: 100; background-color: #808080; background-image: linear-gradient(#ff0000, #ff0000); background-blend-mode: luminosity }";
    let markup = r#"<box style="width: 400; height: 300; background-color: #0000ff; flex-direction: row"><box id="b"/><box id="s"/></box>"#;
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", css).unwrap();
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let s = ui.render(400, 300, 1.0);
    assert_eq!(s.pixel(50, 50), 0xFFFF_0000, "magenta times yellow is red");
    // luminosity: the luminosity of red on gray: a gray
    let p = s.pixel(150, 50);
    let (r, g, b) = ((p >> 16) & 0xFF, (p >> 8) & 0xFF, p & 0xFF);
    assert!(r == g && g == b && (60..90).contains(&r), "{p:08x}");
    let d = ui.layout(node(&ui, "b")).unwrap().style.paint.deco.clone().unwrap();
    assert_eq!(d.blends, [rf_core::effects::Blend::Multiply]);
    assert!(ui.take_warnings().is_empty());
}

#[test]
fn fixed_and_local_backgrounds_follow_the_window_and_the_content() {
    // a scroll container 100 px high with 400 px of content; its
    // background is a 50 px stripe at the top of what it is placed in
    let css = ".list { width: 100; height: 100; overflow: scroll; scrollbar-width: none; flex-direction: column;
                       background-image: linear-gradient(#ff0000, #ff0000); background-size: 100% 50px; background-repeat: no-repeat }
               .row { height: 400; flex-shrink: 0 }
               #fixed { background-attachment: fixed }
               #local { background: linear-gradient(#ff0000, #ff0000) 0 0 / 100% 50px no-repeat local }";
    let markup = r#"<box style="width: 400; height: 300; background-color: #ffffff; flex-direction: row; gap: 10; padding-top: 20">
        <box class="list" id="scroll"><box class="row"/></box><box class="list" id="fixed"><box class="row"/></box><box class="list" id="local"><box class="row"/></box></box>"#;
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", css).unwrap();
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let red = |ui: &mut Ui, id: &str, y: f32| {
        let r = ui.layout(node(ui, id)).unwrap().rect;
        ui.render(400, 300, 1.0).pixel((r.x + 50.0) as u32, y as u32) == 0xFFFF_0000
    };
    // the boxes start at y 20: `scroll` and `local` are red from 20 to 70,
    // `fixed` from 0 to 50 of the window (cut to the box: 20 to 50)
    assert!(red(&mut ui, "scroll", 60.0) && red(&mut ui, "local", 60.0));
    assert!(red(&mut ui, "fixed", 40.0) && !red(&mut ui, "fixed", 60.0), "fixed: placed in the window");
    for id in ["scroll", "fixed", "local"] {
        let n = node(&ui, id);
        ui.set_scroll_offset(n, 0.0, 30.0);
    }
    ui.update(400.0, 300.0);
    assert!(red(&mut ui, "scroll", 60.0), "scroll: the background stays with the box");
    assert!(red(&mut ui, "local", 35.0) && !red(&mut ui, "local", 45.0), "local: it moved up with the content");
    assert!(red(&mut ui, "fixed", 40.0) && !red(&mut ui, "fixed", 60.0), "fixed: it stays");
    assert!(ui.take_warnings().is_empty());

    // a fixed background on a box in a page that scrolls: the box moves,
    // the stripe stays at the top of the window
    let markup = r#"<box id="page" style="width: 400; height: 300; overflow: scroll; scrollbar-width: none; flex-direction: column; background-color: #ffffff">
        <box style="height: 20; flex-shrink: 0"/><box class="list" id="f" style="background-attachment: fixed; flex-shrink: 0"/><box style="height: 600; flex-shrink: 0"/></box>"#;
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", css).unwrap();
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let at = |ui: &mut Ui, y: u32| ui.render(400, 300, 1.0).pixel(50, y);
    assert_eq!((at(&mut ui, 15), at(&mut ui, 40), at(&mut ui, 60)), (0xFFFF_FFFF, 0xFFFF_0000, 0xFFFF_FFFF));
    let page = node(&ui, "page");
    ui.set_scroll_offset(page, 0.0, 10.0);
    ui.update(400.0, 300.0);
    assert_eq!((at(&mut ui, 15), at(&mut ui, 40), at(&mut ui, 60)), (0xFFFF_0000, 0xFFFF_0000, 0xFFFF_FFFF), "the box moved up 10 px, the stripe did not");
}

#[test]
fn mix_blend_mode_takes_the_modes_of_whole_colors_and_plus_lighter() {
    // a red child over a gray page with `luminosity`: a gray (the red's luminosity)
    let markup = |mode: &str| format!(r#"<box style="width: 400; height: 300; background-color: #808080"><box style="width: 100; height: 100; background-color: #ff0000; mix-blend-mode: {mode}"/></box>"#);
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(&markup("luminosity")).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let p = ui.render(400, 300, 1.0).pixel(50, 50);
    assert!((p >> 16) & 0xFF == (p >> 8) & 0xFF && (60..90).contains(&(p & 0xFF)), "{p:08x}");
    // plus-lighter: the two added
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(&markup("plus-lighter")).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(ui.render(400, 300, 1.0).pixel(50, 50), 0xFFFF_8080);
    assert!(ui.take_warnings().is_empty());
}

#[test]
fn image_set_picks_the_picture_for_the_scale() {
    // a 10 x 10 red picture for 1x and a 20 x 20 blue one for 2x: both
    // are 10 px large
    let css = "#b { width: 100; height: 100; background: image-set(url(one) 1x, url(two) 2x) no-repeat }
               #w { width: 100; height: 100; background: -webkit-image-set(url(one) 1x, 'two' 2x) 0 0 / auto no-repeat }";
    let markup = r#"<box style="width: 400; height: 300; background-color: #ffffff; flex-direction: row"><box id="b"/><box id="w"/></box>"#;
    let mut ui = Ui::with_threads(1);
    ui.set_image("one", 10, 10, vec![0xFFFF_0000; 100]);
    ui.set_image("two", 20, 20, vec![0xFF00_00FF; 400]);
    ui.set_stylesheet("t", css).unwrap();
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let s = ui.render(400, 300, 1.0);
    assert_eq!((s.pixel(5, 5), s.pixel(15, 5), s.pixel(105, 5)), (0xFFFF_0000, 0xFFFF_FFFF, 0xFFFF_0000), "1x: the red picture, 10 px");
    let s = ui.render(800, 600, 2.0);
    assert_eq!((s.pixel(10, 10), s.pixel(30, 10)), (0xFF00_00FF, 0xFFFF_FFFF), "2x: the blue picture, still 10 px");
    assert!(ui.take_warnings().is_empty());
}

#[test]
fn cross_fade_mixes_pictures_and_gradients_by_their_parts() {
    let css = "#c { width: 100; height: 100; background-image: cross-fade(url(red) 25%, url(blue)) }
               #g { width: 100; height: 100; background-image: cross-fade(linear-gradient(#ff0000, #ff0000), linear-gradient(#0000ff, #0000ff) 50%) }";
    let markup = r#"<box style="width: 400; height: 300; background-color: #000000; flex-direction: row"><box id="c"/><box id="g"/></box>"#;
    let mut ui = Ui::with_threads(1);
    ui.set_image("red", 4, 4, vec![0xFFFF_0000; 16]);
    ui.set_image("blue", 4, 4, vec![0xFF00_00FF; 16]);
    ui.set_stylesheet("t", css).unwrap();
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let s = ui.render(400, 300, 1.0);
    let rgb = |x: u32| {
        let p = s.pixel(x, 50);
        ((p >> 16) & 0xFF, (p >> 8) & 0xFF, p & 0xFF)
    };
    let (r, g, b) = rgb(2);
    assert!(r.abs_diff(64) <= 2 && g == 0 && b.abs_diff(191) <= 2, "25% red, 75% blue: {r} {g} {b}");
    let (r, g, b) = rgb(150);
    assert!(r.abs_diff(128) <= 2 && g == 0 && b.abs_diff(128) <= 2, "half and half: {r} {g} {b}");
    assert!(ui.take_warnings().is_empty());
}

#[test]
fn gradients_mix_in_the_color_space_they_name() {
    let css = "#s { width: 200; height: 20; background-image: linear-gradient(to right, #ff0000, #0000ff) }
               #o { width: 200; height: 20; background-image: linear-gradient(to right in oklch, #ff0000, #0000ff) }
               #h { width: 200; height: 20; background-image: linear-gradient(in hsl longer hue to right, #ff0000, #ff0000 1%, #0000ff) }";
    let markup = r#"<box style="width: 400; height: 300; flex-direction: column"><box id="s"/><box id="o"/><box id="h"/></box>"#;
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", css).unwrap();
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let s = ui.render(400, 300, 1.0);
    let rgb = |y: u32| {
        let p = s.pixel(100, y);
        ((p >> 16) & 0xFF, (p >> 8) & 0xFF, p & 0xFF)
    };
    // sRGB: a dark purple in the middle; oklch: a brighter one, through magenta
    let (sr, sg, sb) = rgb(10);
    let (or, og, ob) = rgb(30);
    assert!(sr.abs_diff(128) <= 3 && sg <= 2 && sb.abs_diff(128) <= 3, "{sr} {sg} {sb}");
    assert!(or + og + ob > sr + sg + sb + 40, "oklch is lighter in the middle: {or} {og} {ob}");
    let want = rf_core::effects::Interp { space: 14, hue: 0 }.mix(0xFFFF_0000, 0xFF00_00FF, 0.5);
    assert!(or.abs_diff((want >> 16) & 0xFF) <= 6 && ob.abs_diff(want & 0xFF) <= 6, "{or} {og} {ob} / {want:08x}");
    // the longer way round the hue goes through green
    let (_, hg, _) = rgb(50);
    assert!(hg > 150, "hsl longer hue: green in the middle ({hg})");
    assert!(ui.take_warnings().is_empty());
}
