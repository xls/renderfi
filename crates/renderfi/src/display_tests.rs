//! `display`: `contents` (no box), `contents-box`, `flow-root`,
//! `list-item` with its markers (markers.rs), and the two-word forms.

use crate::*;
use rf_render::Cmd;

fn page(css: &str, markup: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", css).unwrap();
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    ui
}

fn rect(ui: &Ui, id: &str) -> (f32, f32, f32, f32) {
    let r = ui.layout(ui.find(id).unwrap_or_else(|| panic!("no node '{id}'"))).unwrap().rect;
    (r.x, r.y, r.width, r.height)
}

fn click(ui: &mut Ui, x: f32, y: f32) -> Vec<Action> {
    let mut a = ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    a.extend(ui.input(Input::PointerUp { x, y, button: PointerButton::Primary }));
    a
}

/// The colors of the filled rectangles in the display list.
fn fills(ui: &mut Ui) -> Vec<u32> {
    let mut out = Vec::new();
    for c in &ui.display_list().cmds {
        match c {
            Cmd::Rect { fill: rf_render::Fill::Solid(color), .. } | Cmd::Border { color, .. } | Cmd::Shadow { color, .. } => out.push(*color),
            _ => {}
        }
    }
    out
}

const CONTENTS: &str = "
  .row { display: flex; gap: 10; width: 400 }
  .c { display: contents; padding: 20; margin: 30; border: 5 solid #ff0000; background-color: #ff00ff; width: 300; opacity: 0.2; transform: translate(50px, 50px); box-shadow: 0 0 4px #000000; overflow: hidden }
  .k { width: 40; height: 20; background-color: #00ff00 }
";

/// `display: contents` has no box: its children are laid out and drawn
/// as children of its parent, and nothing of its own box shows.
#[test]
fn contents_has_no_box_of_its_own() {
    let mut ui = page(CONTENTS, r#"<box class="row"><box id="a" class="k"/><box id="c" class="c" on-click="c"><box id="b" class="k" on-click="b"/><box id="d" class="k"/></box></box>"#);
    // the children are flex items of the row, with its gap; the padding,
    // margin, border and width of the contents node do nothing
    assert_eq!(rect(&ui, "a"), (0.0, 0.0, 40.0, 20.0));
    assert_eq!((rect(&ui, "b").0, rect(&ui, "d").0), (50.0, 100.0));
    assert_eq!(rect(&ui, "c"), (50.0, 0.0, 90.0, 20.0), "the box around the children");
    // nothing of its box is drawn: no background, border, shadow; the
    // children are not faded or moved
    let colors = fills(&mut ui);
    assert!(!colors.contains(&0xFFFF_00FF) && !colors.iter().any(|&c| c & 0xFF_FFFF == 0xFF_0000), "{colors:x?}");
    let style = &ui.layout(ui.find("c").unwrap()).unwrap().style;
    assert!(style.paint.opacity == 1.0 && style.paint.transform.is_none() && style.paint.deco.is_none() && !style.paint.clip);
    // hit tests find the children, never the node itself
    let (b, cc) = (ui.find("b").unwrap(), ui.find("c").unwrap());
    assert_eq!(ui.hit_test(55.0, 10.0), Some(b));
    assert_eq!(ui.hit_test(95.0, 10.0), ui.context().root(), "the gap between the children is the row's");
    // a click on a child without a handler goes up through the contents node
    let acts = click(&mut ui, 105.0, 10.0);
    assert_eq!(acts.iter().filter(|a| a.event == "click").map(|a| (a.node, &*a.name)).collect::<Vec<_>>(), [(cc, "c")]);
    let acts = click(&mut ui, 55.0, 10.0);
    assert_eq!(acts.iter().filter(|a| a.event == "click").map(|a| (a.node, &*a.name)).collect::<Vec<_>>(), [(b, "b")]);
    let w = ui.take_warnings();
    assert!(w.is_empty(), "{w:?}");
}

/// A node with `display: contents` is hovered when a child is, and its
/// inherited styles reach the children.
#[test]
fn contents_is_hovered_through_its_children_and_passes_styles_on() {
    let css = ".c { display: contents; color: #123456 } .c:hover .k { width: 70 } .k { width: 40; height: 20 }";
    let mut ui = page(css, r#"<box style="width: 400"><box id="c" class="c"><text id="k" class="k">x</text></box></box>"#);
    let k = ui.find("k").unwrap();
    assert_eq!(ui.layout(k).unwrap().style.text.color, 0xFF12_3456);
    ui.input(Input::PointerMove { x: 10.0, y: 10.0 });
    ui.update(400.0, 300.0);
    assert_eq!(rect(&ui, "k").2, 70.0, ":hover holds for the contents node");
    ui.input(Input::PointerMove { x: 300.0, y: 200.0 });
    ui.update(400.0, 300.0);
    assert_eq!(rect(&ui, "k").2, 40.0);
}

/// A leaf with `display: contents` and nothing to show takes no space
/// (no gap for it); a text with it shows its text.
#[test]
fn an_empty_contents_leaf_takes_no_space() {
    let css = ".row { display: flex; gap: 10; width: 400 } .k { width: 40; height: 20 } .c { display: contents; width: 50; height: 50 }";
    let ui = page(css, r#"<box class="row"><box id="a" class="k"/><box class="c"/><box id="b" class="k"/><text id="t" class="c">word</text></box>"#);
    assert_eq!(rect(&ui, "b").0, 50.0);
    let t = rect(&ui, "t");
    assert!(t.0 == 100.0 && t.2 > 10.0, "{t:?}");
}

/// `display: contents-box` (renderfi): the box around the children keeps
/// its background and takes the pointer (table rows of the HTML preset).
#[test]
fn contents_box_keeps_the_box_around_the_children() {
    let css = ".row { display: flex; gap: 10; width: 400 } .c { display: contents-box; background-color: #ff00ff; padding: 20 } .k { width: 40; height: 20 }";
    let mut ui = page(css, r#"<box class="row"><box id="c" class="c"><box class="k"/><box class="k"/></box></box>"#);
    assert_eq!(rect(&ui, "c"), (0.0, 0.0, 90.0, 20.0), "no padding: the box around the children");
    assert!(fills(&mut ui).contains(&0xFFFF_00FF));
    assert_eq!(ui.hit_test(45.0, 10.0), ui.find("c"), "the gap is in its box");
}

/// `display: flow-root` is a block whose children's margins do not
/// collapse through its edges.
#[test]
fn flow_root_holds_the_margins_of_its_children() {
    let css = ".outer { display: block; width: 200 } .b { display: block } .f { display: flow-root } .m { display: block; height: 10; margin: 15 0 }";
    let ui = page(css, r#"<box class="outer"><box id="b" class="b"><box class="m"/></box><box id="f" class="f"><box class="m"/></box></box>"#);
    // the block: its child's margins come out of it (and collapse with the next box's)
    assert_eq!(rect(&ui, "b"), (0.0, 15.0, 200.0, 10.0));
    // the flow root: they stay inside
    assert_eq!(rect(&ui, "f"), (0.0, 40.0, 200.0, 40.0));
}

/// The two-word forms of `display` are read as the one-word values.
#[test]
fn two_word_display_values_are_read() {
    let css = ".a { display: block flow-root } .b { display: inline flex } .c { display: block grid } .d { display: list-item block }";
    let ui = page(css, r#"<box><box id="a" class="a"/><box id="b" class="b"/><box id="c" class="c"/><box id="d" class="d"/></box>"#);
    let s = |id: &str| ui.layout(ui.find(id).unwrap()).unwrap().style.clone();
    assert!(s("a").layout.flow_root && s("a").layout.display == rf_layout::Display::Block);
    assert_eq!(s("b").layout.display, rf_layout::Display::Flex);
    assert_eq!(s("c").layout.display, rf_layout::Display::Grid);
    assert!(s("d").list_item);
}

fn marker_of(ui: &Ui, id: &str) -> Option<(NodeId, String)> {
    let m = ui.find_marker(ui.find(id).unwrap())?;
    Some((m, ui.get(m, "text").unwrap().as_str().unwrap_or("").to_string()))
}

/// Any node with `display: list-item` gets a marker from its
/// `list-style-type`, numbered by the `list-item` counter, without the
/// HTML preset.
#[test]
fn list_items_get_markers_without_the_preset() {
    let css = "
      .list { display: block; padding-left: 40; list-style-type: lower-roman; counter-reset: list-item 2 }
      .item { display: list-item }
      .plain { display: block }
      .item::marker { color: #ff0000 }
      #i3 { list-style-type: '-> ' }
    ";
    let markup = r#"<box id="list" class="list"><box id="i1" class="item"><text>one</text></box><box id="i2" class="item"><text>two</text></box><box id="i3" class="item"><text>three</text></box><text id="t4" class="item">four</text></box>"#;
    let mut ui = page(css, markup);
    assert_eq!(marker_of(&ui, "i1").unwrap().1, "iii. ");
    assert_eq!(marker_of(&ui, "i2").unwrap().1, "iv. ");
    assert_eq!(marker_of(&ui, "i3").unwrap().1, "-> ");
    // outside: before the item, out of the flow, ending at its start
    let (m, _) = marker_of(&ui, "i1").unwrap();
    let ml = ui.layout(m).unwrap();
    assert_eq!(ml.rect.x + ml.rect.width, 40.0);
    assert_eq!(ml.style.text.color, 0xFFFF_0000, "::marker rules style it");
    assert_eq!(rect(&ui, "i1").0, 40.0);
    // a text item: the marker is its first word
    let (m, text) = marker_of(&ui, "t4").unwrap();
    assert_eq!((text.as_str(), ui.context().node(m).unwrap().parent), ("vi. ", ui.find("t4")));
    // an item that stops being one loses its marker; the numbers move on
    let i1 = ui.find("i1").unwrap();
    ui.set_class(i1, "plain", true).unwrap();
    ui.set_class(i1, "item", false).unwrap();
    ui.update(400.0, 300.0);
    assert!(marker_of(&ui, "i1").is_none());
    assert_eq!(marker_of(&ui, "i2").unwrap().1, "iii. ");
    // `none`: no marker
    ui.set_stylesheet("more", "#i2 { list-style: none }").unwrap();
    ui.update(400.0, 300.0);
    assert!(marker_of(&ui, "i2").is_none());
}

/// The markers follow the change. An update that styles nodes outside
/// the lists, or one item, looks at no other item: a hover over a button
/// in a page with 200 list items costs nothing for the lists.
#[test]
fn markers_follow_the_change_not_the_number_of_items() {
    let css = "
      .list { display: block; padding-left: 40 }
      .list.roman { list-style-type: lower-roman }
      .item { display: list-item }
      .item.star { list-style-type: '* ' }
      .btn { width: 50; height: 20 }
      .btn.on { background-color: #ff0000 }
      .hide { display: none }
    ";
    let items: String = (0..200).map(|i| format!(r#"<box id="i{i}" class="item"><text id="t{i}">item {i}</text></box>"#)).collect();
    let markup = format!(r#"<box style="flex-direction: column"><box id="btn" class="btn"/><box id="wrap"><box id="list" class="list">{items}</box></box></box>"#);
    let mut ui = page(css, &markup);
    assert_eq!(marker_of(&ui, "i0").unwrap().1, "\u{2022} ");
    assert_eq!(marker_of(&ui, "i199").unwrap().1, "\u{2022} ");
    let find = |ui: &Ui, id: &str| ui.find(id).unwrap();
    // a node that is no part of a list
    let looked = ui.markers.looked;
    let btn = find(&ui, "btn");
    ui.set_class(btn, "on", true).unwrap();
    assert!(ui.update(400.0, 300.0).styled > 0);
    assert_eq!(ui.markers.looked - looked, 0, "a button was styled: no item is looked at");
    // a text inside an item
    let t7 = find(&ui, "t7");
    ui.set(t7, "color", "#00ff00").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(ui.markers.looked - looked, 0, "a node below an item was styled: no item is looked at");
    // one item
    let i7 = find(&ui, "i7");
    ui.set_class(i7, "star", true).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(marker_of(&ui, "i7").unwrap().1, "* ");
    // (once for its new style, and once more after its marker got the new text)
    assert!((1..=2).contains(&(ui.markers.looked - looked)), "one item was styled: only that item is looked at ({} looks)", ui.markers.looked - looked);
    // the list: what its items inherit is new, every item follows
    let list = find(&ui, "list");
    ui.set_class(list, "roman", true).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(marker_of(&ui, "i0").unwrap().1, "i. ");
    assert_eq!(marker_of(&ui, "i7").unwrap().1, "* ");
    assert_eq!(marker_of(&ui, "i199").unwrap().1, "cc. ");
    // a node above the list that hides it, and shows it again
    let wrap = find(&ui, "wrap");
    ui.set_class(wrap, "hide", true).unwrap();
    ui.update(400.0, 300.0);
    assert!(marker_of(&ui, "i3").is_none(), "a hidden item has no marker");
    ui.set_class(wrap, "hide", false).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(marker_of(&ui, "i3").unwrap().1, "iv. ");
    // an item that goes: the numbers after it move on
    let looked = ui.markers.looked;
    let i0 = find(&ui, "i0");
    ui.destroy(i0).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(marker_of(&ui, "i1").unwrap().1, "i. ");
    assert_eq!(marker_of(&ui, "i199").unwrap().1, "cxcix. ");
    assert!(ui.markers.looked - looked >= 199, "the tree changed: every item is looked at");
    // and at rest again nothing is looked at
    let looked = ui.markers.looked;
    ui.set_class(btn, "on", false).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(ui.markers.looked - looked, 0);
}

/// `list-style-position: inside` puts the marker in the item's first
/// text, as its first word; `list-style-image` shows a picture.
#[test]
fn inside_markers_and_marker_pictures() {
    let css = ".item { display: list-item; list-style: square inside; width: 300 } .box { display: list-item; list-style-position: inside } #pic { list-style-image: url('dot.png') }";
    let markup = r#"<box style="display: block; width: 400"><box id="a" class="item"><text id="t">first</text></box><box id="b" class="box"><box id="inner" style="height: 10"/></box><box id="pic" class="item"><text>x</text></box></box>"#;
    let ui = page(css, markup);
    let (m, text) = marker_of(&ui, "a").unwrap();
    assert_eq!(text, "\u{25AA} ");
    assert_eq!(ui.context().node(m).unwrap().parent, ui.find("t"), "inside the first text");
    // a box first: a line of its own, in the flow
    let (m, _) = marker_of(&ui, "b").unwrap();
    assert_eq!(ui.context().node(m).unwrap().parent, ui.find("b"));
    assert!(rect(&ui, "inner").1 > 0.0, "the marker's line comes first");
    // a picture
    let (m, text) = marker_of(&ui, "pic").unwrap();
    assert_eq!(text, "");
    let img = ui.context().node(m).unwrap().children[0];
    assert_eq!(ui.get(img, "src").unwrap(), Value::from("dot.png"));
}

/// The paint order of CSS: a positioned node without a `z-index` is
/// drawn (and hit) after the in-flow siblings that follow it; one that
/// no in-flow sibling follows stays in tree order; `position: relative`
/// set by a rule counts too.
#[test]
fn positioned_nodes_are_drawn_after_later_in_flow_siblings() {
    let css = ".card { width: 200; height: 100; flex-direction: column } .over { position: absolute; left: 0; top: 0; width: 200; height: 100; background-color: #ff0000 }
               .body { height: 100; background-color: #00ff00 } .rel { position: relative; height: 10; background-color: #0000ff }";
    let mut ui = page(css, r#"<box><box class="card"><box id="over" class="over"/><box id="body" class="body"/></box></box>"#);
    let order = |ui: &mut Ui| fills(ui).into_iter().filter(|c| [0xFFFF_0000, 0xFF00_FF00, 0xFF00_00FF].contains(c)).collect::<Vec<_>>();
    assert_eq!(order(&mut ui), [0xFF00_FF00, 0xFFFF_0000], "the overlay is drawn last");
    assert_eq!(ui.hit_test(50.0, 50.0), ui.find("over"), "and hit first");
    // the body goes before the overlay: tree order is the right order, nothing is lifted
    let (over, body) = (ui.find("over").unwrap(), ui.find("body").unwrap());
    let card = ui.context().node(over).unwrap().parent.unwrap();
    ui.insert_child(card, 0, body).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(order(&mut ui), [0xFF00_FF00, 0xFFFF_0000]);
    assert!(ui.frame.auto_lifted.is_empty());
    // a declared `relative` node before an in-flow sibling is lifted too
    ui.set_class(over, "over", false).unwrap();
    ui.set_class(over, "rel", true).unwrap();
    ui.insert_child(card, 0, over).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(order(&mut ui), [0xFF00_FF00, 0xFF00_00FF]);
}

/// The paint order of CSS for a node in the flow that is a stacking
/// context (an opacity below 1, a transform, a filter, backdrop-filter,
/// the glass material): it is drawn like a positioned node with
/// `z-index: 0`, so over an absolute sibling before it, and it is hit
/// first. A plain node in the flow stays under that sibling. (The panel
/// of the showcase's Liquid Glass demo lay under its feed of photos, and
/// its Open button could not be clicked.)
#[test]
fn a_stacking_context_in_the_flow_is_drawn_over_an_absolute_sibling_before_it() {
    let css = ".scene { position: relative; width: 300; height: 200 } .feed { position: absolute; left: 0; top: 0; width: 300; height: 200; background-color: #ff0000 }
               .panel { width: 100; height: 100; background-color: #00ff00 }";
    for (extra, lifts) in [("", false), ("opacity: 0.9", true), ("transform: rotate(1deg)", true), ("filter: blur(1px)", true), ("backdrop-filter: blur(4px)", true), ("material: liquid-glass", true)] {
        let mut ui = page(css, &format!(r#"<box><box class="scene"><box id="feed" class="feed"/><box id="panel" class="panel" style="{extra}"><box id="button" style="width: 40; height: 20"/></box></box></box>"#));
        let flat = ui.display_list().flatten();
        let order: Vec<u32> = flat.cmds.iter().filter_map(|c| if let Cmd::Rect { fill: rf_render::Fill::Solid(c), .. } = c { Some(*c & 0xFF_FFFF) } else { None }).filter(|c| [0xFF_0000, 0x00_FF00].contains(c)).collect();
        let hit = ui.hit_test(20.0, 10.0);
        if lifts {
            assert_eq!(order, [0xFF_0000, 0x00_FF00], "{extra}: the panel is drawn over the feed");
            assert_eq!(hit, ui.find("button"), "{extra}: and its button is hit");
        } else {
            assert_eq!(order, [0x00_FF00, 0xFF_0000], "a plain panel stays under the feed");
            assert_eq!(hit, ui.find("feed"));
        }
    }
    // a plain box in the flow after the panel: the feed is lifted over it,
    // and the panel after the feed is lifted over the feed
    let mut ui = page(&format!("{css} .low {{ height: 60; margin-top: -40; background-color: #0000ff }}"), r#"<box><box class="scene"><box id="feed" class="feed"/><box id="panel" class="panel" style="opacity: 0.9"/><box id="low" class="low"/></box></box>"#);
    let flat = ui.display_list().flatten();
    let order: Vec<u32> = flat.cmds.iter().filter_map(|c| if let Cmd::Rect { fill: rf_render::Fill::Solid(c), .. } = c { Some(*c & 0xFF_FFFF) } else { None }).filter(|c| [0xFF_0000, 0x00_FF00, 0x00_00FF].contains(c)).collect();
    // (the plain box is under the opaque feed: it may be left out)
    assert_eq!(order.iter().filter(|&&c| c != 0x00_00FF).copied().collect::<Vec<_>>(), [0xFF_0000, 0x00_FF00], "the feed, then the panel");
    assert!(order.iter().position(|&c| c == 0x00_00FF).is_none_or(|i| i == 0), "the plain box first");
    assert_eq!(ui.hit_test(20.0, 10.0), ui.find("panel"));
    assert_eq!(ui.hit_test(20.0, 110.0), ui.find("feed"), "the plain box is under the feed");
    // the opacity goes back to 1: under the feed again
    let mut ui = page(css, r#"<box><box class="scene"><box id="feed" class="feed"/><box id="panel" class="panel" style="opacity: 0.5"/></box></box>"#);
    assert_eq!(ui.hit_test(20.0, 10.0), ui.find("panel"));
    ui.set_style(ui.find("panel").unwrap(), "opacity: 1").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(ui.hit_test(20.0, 10.0), ui.find("feed"));
}
