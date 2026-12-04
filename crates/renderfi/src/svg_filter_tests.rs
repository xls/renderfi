//! SVG filters on nodes (svg_filters.rs): `filter: url(#id)` and
//! `backdrop-filter: url(#id)`, alone and in a list with filter functions,
//! with the `<filter>` in an inline `<svg>` of the page or in an SVG file.

use crate::Ui;
use rf_core::effects::{FilterFn, FilterList, FilterUrl};
use rf_render::filter_graph::{GraphOp, Input, Kind};
use rf_render::{Cmd, DisplayList, FilterOp, Layer, Rect};
use std::sync::Arc;

fn ui_with(css: &str, markup: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", css).unwrap();
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(400.0, 300.0);
    ui
}

fn frame(ui: &mut Ui) -> DisplayList {
    ui.update(400.0, 300.0);
    ui.display_list().clone()
}

fn layers(list: &DisplayList) -> Vec<&Layer> {
    list.cmds.iter().filter_map(|c| if let Cmd::PushLayer(l) = c { Some(&**l) } else { None }).collect()
}

fn graph_of(op: &FilterOp) -> &Arc<GraphOp> {
    match op {
        FilterOp::Graph(g) => g,
        other => panic!("a graph, not {other:?}"),
    }
}

/// A page with a box of 200 x 100 at 40, 30 and an inline `<svg>` that is
/// not shown, as web pages write their filters.
fn page(filters: &str, style: &str) -> String {
    format!(
        r#"<box id="page" style="width: 400; height: 300; background-color: #ffffff; padding: 30 40">
             <svg style="display: none"><defs>{filters}</defs></svg>
             <box id="card" style="width: 200; height: 100; background-color: #ff0000; {style}"><box style="width: 50; height: 50; background-color: #0000ff"/></box>
           </box>"#
    )
}

#[test]
fn a_filter_list_reads_url() {
    let list = FilterList::parse("url(#glass) blur(2px) saturate(1.4)").unwrap();
    assert_eq!(list.0, [FilterFn::Url(FilterUrl::new("#glass")), FilterFn::Blur(2.0), FilterFn::Saturate(1.4)]);
    assert_eq!(FilterList::parse("url('effects.svg#goo')").unwrap().0, [FilterFn::Url(FilterUrl::new("effects.svg#goo"))]);
    assert_eq!(FilterUrl::new("effects.svg#goo").text().as_ref(), "effects.svg#goo");
    assert!(FilterList::parse("url(effects.svg)").unwrap_err().contains("names no element"));
    // the same filter stays in a transition; another one switches
    let (a, b) = (FilterList::parse("url(#a) blur(2px)").unwrap(), FilterList::parse("url(#a) blur(6px)").unwrap());
    assert_eq!(a.mix(&b, 0.5).unwrap().0, [FilterFn::Url(FilterUrl::new("#a")), FilterFn::Blur(4.0)]);
    assert!(a.mix(&FilterList::parse("url(#b) blur(6px)").unwrap(), 0.5).is_none());
}

#[test]
fn a_node_with_a_url_filter_gets_a_layer_with_the_graph() {
    let mut ui = ui_with("", &page(r#"<filter id="soft"><feGaussianBlur stdDeviation="3"/></filter>"#, "filter: url(#soft)"));
    let list = frame(&mut ui);
    let found = layers(&list);
    assert_eq!(found.len(), 1);
    // the layer holds the filter region: the box with a tenth around it
    assert_eq!(found[0].bounds, Rect::new(20.0, 20.0, 240.0, 120.0));
    let ops = found[0].filter.as_deref().unwrap();
    assert_eq!(ops.len(), 1);
    let graph = graph_of(&ops[0]);
    // the graph's coordinates start at the corner of the layer's bounds
    assert_eq!(graph.graph.region, [0.0, 0.0, 240.0, 120.0]);
    assert_eq!(graph.graph.prims[0].kind, Kind::Blur { input: Input::Source, sigma: [3.0, 3.0] });
    // a frame later the same graph is used: nothing is made again
    ui.set_style(ui.find("page").unwrap(), "width: 400; height: 300; background-color: #eeeeee; padding: 30 40").unwrap();
    let again = frame(&mut ui);
    assert!(Arc::ptr_eq(graph, graph_of(&layers(&again)[0].filter.as_deref().unwrap()[0])));
    // the filter is drawn: the red box is soft at its edge, the page past the region is white
    let s = ui.render(400, 300, 1.0);
    let (edge, inside, far) = (s.pixel(40, 80), s.pixel(140, 100), s.pixel(300, 200));
    assert!(edge != 0xFFFF_0000 && edge != 0xFFEE_EEEE, "{edge:08x}");
    assert_eq!((inside, far), (0xFFFF_0000, 0xFFEE_EEEE));
}

#[test]
fn a_url_filter_in_a_list_with_functions() {
    let mut ui = ui_with("", &page(r#"<filter id="tint" x="0" y="0" width="1" height="1"><feColorMatrix type="hueRotate" values="120"/></filter>"#, "filter: url(#tint) blur(2px) brightness(1.2)"));
    let list = frame(&mut ui);
    let ops = layers(&list)[0].filter.as_deref().unwrap().to_vec();
    assert!(matches!(ops.as_slice(), [FilterOp::Graph(_), FilterOp::Blur(b), FilterOp::Color(_)] if *b == 2.0), "{ops:?}");
    // the region is the box: the layer is the box (the blur's room is the renderer's)
    assert_eq!(layers(&list)[0].bounds, Rect::new(40.0, 30.0, 200.0, 100.0));
    // hue-rotate(120deg) turns red into green
    ui.set_style(ui.find("card").unwrap(), "width: 200; height: 100; background-color: #ff0000; filter: url(#tint)").unwrap();
    ui.update(400.0, 300.0);
    let p = ui.render(400, 300, 1.0).pixel(200, 110);
    assert!((p >> 8) & 0xFF > 0x60 && (p >> 16) & 0xFF < 0x40, "{p:08x}");
}

#[test]
fn a_backdrop_filter_takes_a_url_too() {
    let filters = r#"<filter id="glass" x="0" y="0" width="1" height="1" color-interpolation-filters="sRGB"><feOffset dx="20" dy="0"/></filter>"#;
    let markup = format!(
        r#"<box id="page" style="width: 400; height: 300; background-color: #ffffff">
             <svg width="0" height="0"><defs>{filters}</defs></svg>
             <box style="position: absolute; left: 0; top: 0; width: 100; height: 300; background-color: #0000ff"/>
             <box id="glass" style="position: absolute; left: 50; top: 50; width: 200; height: 100; backdrop-filter: url(#glass) saturate(1.5)"/>
           </box>"#
    );
    let mut ui = ui_with("", &markup);
    let list = frame(&mut ui);
    let backdrop = list.cmds.iter().find_map(|c| if let Cmd::Backdrop { rect, filter, .. } = c { Some((*rect, filter.clone())) } else { None }).expect("a backdrop");
    assert_eq!(backdrop.0, Rect::new(50.0, 50.0, 200.0, 100.0));
    assert!(matches!(&*backdrop.1, [FilterOp::Graph(_), FilterOp::Color(_)]), "{:?}", backdrop.1);
    // the graph starts at the corner of the box
    assert_eq!(graph_of(&backdrop.1[0]).graph.region, [0.0, 0.0, 200.0, 100.0]);
    // what is behind the glass is moved 20 px to the right: blue up to 120, not 100
    let s = ui.render(400, 300, 1.0);
    assert_eq!((s.pixel(110, 100), s.pixel(110, 200), s.pixel(130, 100)), (0xFF00_00FF, 0xFFFF_FFFF, 0xFFFF_FFFF));
}

#[test]
fn a_url_to_nothing_leaves_the_filter_out() {
    let mut ui = ui_with("", &page("", "filter: url(#nothing) blur(1px)"));
    let list = frame(&mut ui);
    let ops = layers(&list)[0].filter.as_deref().unwrap().to_vec();
    assert_eq!(ops, [FilterOp::Blur(1.0)]);
    // only a url to nothing: the node is drawn as it is
    let mut ui = ui_with("", &page("", "filter: url(#nothing)"));
    let list = frame(&mut ui);
    assert!(layers(&list).iter().all(|l| l.filter.is_none()));
    assert_eq!(ui.render(400, 300, 1.0).pixel(140, 100), 0xFFFF_0000);
    // the filter comes later (an SVG the app registers): the node is drawn again with it
    ui.add_svg("late", r##"<svg xmlns="http://www.w3.org/2000/svg"><filter id="nothing"><feFlood flood-color="#00ff00"/></filter></svg>"##).unwrap();
    let list = frame(&mut ui);
    assert!(matches!(layers(&list)[0].filter.as_deref(), Some([FilterOp::Graph(_)])));
    assert_eq!(ui.render(400, 300, 1.0).pixel(140, 100), 0xFF00_FF00);
}

#[test]
fn a_filter_of_an_svg_file_by_its_name() {
    let mut ui = Ui::with_threads(1);
    ui.add_svg("effects.svg", r##"<svg xmlns="http://www.w3.org/2000/svg"><filter id="flood" x="0" y="0" width="1" height="1"><feFlood flood-color="#0000ff" flood-opacity="1"/></filter><filter id="other"><feFlood flood-color="#00ff00"/></filter></svg>"##).unwrap();
    let root = ui.load_markup(&page("", "filter: url(effects.svg#flood)")).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(ui.render(400, 300, 1.0).pixel(140, 100), 0xFF00_00FF);
    // a filter with that id in another document is not it
    ui.set_style(ui.find("card").unwrap(), "width: 200; height: 100; background-color: #ff0000; filter: url(missing.svg#flood)").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(ui.render(400, 300, 1.0).pixel(140, 100), 0xFFFF_0000);
}

#[test]
fn the_picture_of_an_fe_image_is_a_picture_of_the_page() {
    // a map of 2 x 1 pixels: red on the left, green on the right
    let mut ui = Ui::with_threads(1);
    ui.set_image("map", 2, 1, vec![0xFFFF_0000, 0xFF00_FF00]);
    let filters = r#"<filter id="pic" x="0" y="0" width="1" height="1" color-interpolation-filters="sRGB"><feImage href="map" preserveAspectRatio="none"/></filter>"#;
    let root = ui.load_markup(&page(filters, "filter: url(#pic)")).unwrap();
    ui.set_root(root).unwrap();
    let list = frame(&mut ui);
    let ops = layers(&list)[0].filter.as_deref().unwrap().to_vec();
    let graph = graph_of(&ops[0]);
    assert_eq!(graph.images.len(), 1);
    let s = ui.render(400, 300, 1.0);
    assert_eq!((s.pixel(60, 80), s.pixel(220, 80)), (0xFFFF_0000, 0xFF00_FF00));
    // new pixels under the name: a new graph (the renderer keeps nothing of the old one)
    ui.set_image("map", 2, 1, vec![0xFF00_00FF, 0xFF00_00FF]);
    let list = frame(&mut ui);
    let now = graph_of(&layers(&list)[0].filter.as_deref().unwrap()[0]).clone();
    assert_ne!(now.id, graph.id);
    assert_eq!(ui.render(400, 300, 1.0).pixel(60, 80), 0xFF00_00FF);
}

#[test]
fn a_filter_written_in_an_html_page() {
    // (the HTML preset: an inline svg with `display: none`, names as written)
    let markup = r##"<link rel="preset" href="html">
        <style>
          body { margin: 0; background: #ffffff }
          .duo { width: 200px; height: 100px; background: #808080; filter: url(#duotone) }
        </style>
        <body>
        <svg style="display:none" xmlns="http://www.w3.org/2000/svg">
          <filter id="duotone" color-interpolation-filters="sRGB" x="0" y="0" width="100%" height="100%">
            <feColorMatrix type="matrix" values=".33 .33 .33 0 0  .33 .33 .33 0 0  .33 .33 .33 0 0  0 0 0 1 0"/>
            <feComponentTransfer>
              <feFuncR type="table" tableValues="0 1"/>
              <feFuncG type="table" tableValues="0 0"/>
              <feFuncB type="table" tableValues="1 0"/>
            </feComponentTransfer>
          </filter>
        </svg>
        <div class="duo"></div>
        </body>"##;
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    // gray 0x80 through the matrix (0.99 * 0.502) and the tables: red 0.497, green 0, blue 0.503
    let p = ui.render(400, 300, 1.0).pixel(100, 50);
    let ch = |s: u32| ((p >> s) & 0xFF) as i32;
    assert!((ch(16) - 0x7F).abs() <= 2 && ch(8) == 0 && (ch(0) - 0x80).abs() <= 2, "{p:08x}");
}
