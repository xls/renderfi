//! Icon slots and parts that never overlap: every icon of a widget is a box
//! of `--rf-icon-size`, and the picture is fitted inside it. A huge or a very
//! wide SVG under a built-in icon name, or as an app's own icon, changes
//! the size of no control. The parts of a field (text, arrows, buttons)
//! never lie on each other, in any skin, wide or narrow, while typing too.

#[path = "../../../examples/skins/demo.rs"]
mod demo;

use demo::{Gallery, SIZE, node};
use renderfi::{NodeId, Ui};
use rf_widgets::skin::{Scheme, Skin};

/// 2000 x 2000 and 2000 x 20: far larger than any slot.
const HOSTILE: [&str; 2] = [
    r#"<svg viewBox="0 0 2000 2000" width="2000" height="2000"><rect width="2000" height="2000" fill="currentColor"/></svg>"#,
    r#"<svg viewBox="0 0 2000 20" width="2000" height="20"><rect width="2000" height="20" fill="currentColor"/></svg>"#,
];

fn open(skin: Skin, width: f32) -> (Ui, Gallery) {
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    let mut g = demo::load(&mut ui, skin, Scheme::Dark);
    settle(&mut ui, &mut g, width);
    (ui, g)
}

fn settle(ui: &mut Ui, g: &mut Gallery, width: f32) {
    for _ in 0..4 {
        ui.update(width, SIZE.1);
        g.frame(ui);
    }
    ui.update(width, SIZE.1);
}

/// Every node that is laid out, with its box.
fn boxes(ui: &Ui) -> Vec<(NodeId, [f32; 4])> {
    ui.context().tree().iter().filter_map(|n| ui.screen_rect(n.id).map(|r| (n.id, [r.x, r.y, r.width, r.height]))).collect()
}

/// The parts of `field` that show (direct children with a size).
fn shown_parts(ui: &Ui, field: NodeId) -> Vec<(NodeId, renderfi::Rect)> {
    let ctx = ui.context();
    let Some(n) = ctx.node(field) else { return Vec::new() };
    n.children
        .iter()
        .filter_map(|&c| ui.screen_rect(c).filter(|r| r.width > 0.0 && r.height > 0.0).map(|r| (c, r)))
        .collect()
}

/// No two shown parts of a field overlap, and each is inside the field.
fn no_overlap(ui: &Ui, what: &str, field: NodeId, bad: &mut Vec<String>) {
    let f = ui.screen_rect(field).unwrap();
    let parts = shown_parts(ui, field);
    for (i, (a, ra)) in parts.iter().enumerate() {
        if ra.x < f.x - 0.5 || ra.x + ra.width > f.x + f.width + 0.5 {
            bad.push(format!("{what}: {} sticks out of {}: {ra:?} in {f:?}", rf_testkit::describe(ui, *a), rf_testkit::describe(ui, field)));
        }
        for (b, rb) in &parts[i + 1..] {
            let w = (ra.x + ra.width).min(rb.x + rb.width) - ra.x.max(rb.x);
            let h = (ra.y + ra.height).min(rb.y + rb.height) - ra.y.max(rb.y);
            if w > 0.5 && h > 0.5 {
                bad.push(format!("{what}: {} and {} overlap: {ra:?} {rb:?}", rf_testkit::describe(ui, *a), rf_testkit::describe(ui, *b)));
            }
        }
    }
}

/// The fields of the gallery: text, password, search, number, combo, date, time, select.
fn fields(ui: &Ui) -> Vec<NodeId> {
    let ctx = ui.context();
    let types = ["input", "password-field", "search-field", "number-field", "combo-box", "date-picker", "time-picker", "select"];
    let want: Vec<_> = types.iter().filter_map(|t| ctx.registry().find(ctx.intern(t))).collect();
    ctx.tree().iter().filter(|n| want.contains(&n.ty) && ui.screen_rect(n.id).is_some()).map(|n| n.id).collect()
}

fn check_fields(ui: &Ui, what: &str, bad: &mut Vec<String>) {
    let all = fields(ui);
    assert!(all.len() >= 9, "{what}: the gallery's fields: {}", all.len());
    for f in all {
        no_overlap(ui, what, f, bad);
    }
}

#[test]
fn the_parts_of_a_field_never_overlap() {
    let mut bad = Vec::new();
    for skin in Skin::ALL {
        // wide, and as narrow as the page gets before it scrolls
        for width in [SIZE.0, 900.0] {
            let what = format!("{} at {width}", skin.name());
            let (mut ui, mut g) = open(skin, width);
            check_fields(&ui, &what, &mut bad);
            // the pointer on a number field (the arrows show) and typing in it
            let number = node(&ui, "number");
            let r = ui.screen_rect(number).unwrap();
            g.input(&mut ui, renderfi::Input::PointerMove { x: r.x + r.width / 2.0, y: r.y + r.height / 2.0 });
            settle(&mut ui, &mut g, width);
            check_fields(&ui, &format!("{what}, pointer on #number"), &mut bad);
            g.click(&mut ui, number);
            settle(&mut ui, &mut g, width);
            assert!(ui.has_class(number, "editing"), "{what}: a click types in the number field");
            check_fields(&ui, &format!("{what}, typing in #number"), &mut bad);
        }
    }
    assert!(bad.is_empty(), "{} overlaps:\n{}", bad.len(), bad.join("\n"));
}

/// A huge and a very wide picture under every built-in icon name: in every
/// skin, every node of the gallery keeps its box (the page, with a menu
/// open, with the dialog and toasts), and the fields' parts do not overlap.
#[test]
fn a_huge_icon_changes_the_size_of_no_control() {
    let mut bad = Vec::new();
    for skin in Skin::ALL {
        let (mut normal, mut gn) = open(skin, SIZE.0);
        let want = boxes(&normal);
        gn.show_overlays(&mut normal);
        settle(&mut normal, &mut gn, SIZE.0);
        let want_overlays = boxes(&normal);
        for (k, svg) in HOSTILE.iter().enumerate() {
            let what = format!("{} with icon {k}", skin.name());
            let (mut ui, mut g) = open(skin, SIZE.0);
            assert!(rf_widgets::icon_names().count() > 10);
            for name in rf_widgets::icon_names() {
                ui.add_svg(name, svg).unwrap();
            }
            settle(&mut ui, &mut g, SIZE.0);
            let compare = |ui: &Ui, want: &[(NodeId, [f32; 4])], at: &str, bad: &mut Vec<String>| {
                let have = boxes(ui);
                for ((n, a), (_, b)) in want.iter().zip(&have) {
                    if a.iter().zip(b).any(|(x, y)| (x - y).abs() > 0.01) {
                        bad.push(format!("{what}{at}: {} is {b:?}, not {a:?}", rf_testkit::describe(ui, *n)));
                    }
                }
                assert_eq!(want.len(), have.len(), "{what}{at}: the same nodes");
            };
            compare(&ui, &want, "", &mut bad);
            check_fields(&ui, &what, &mut bad);
            g.show_overlays(&mut ui);
            settle(&mut ui, &mut g, SIZE.0);
            compare(&ui, &want_overlays, ", overlays", &mut bad);
        }
    }
    bad.truncate(40);
    assert!(bad.is_empty(), "controls change size with a large icon:\n{}", bad.join("\n"));
}

/// An app's own icons (a huge picture) on a button, a toolbar button, a menu
/// item and a tree row take the slot's size: 1em by default, the
/// `--rf-icon-size` a skin or the app sets otherwise.
#[test]
fn an_app_icon_fits_its_slot() {
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::unstyled()).unwrap();
    rf_widgets::skin::set(&mut ui, Skin::Default).unwrap();
    ui.add_svg("huge", HOSTILE[0]).unwrap();
    ui.set_stylesheet("app", "#big { --rf-icon-size: 24 }").unwrap();
    let markup = r#"
        <box style="padding: 20; gap: 10; align-items: flex-start">
          <button id="b"><svg id="b-icon" src="huge"/><text>Go</text></button>
          <button id="big"><svg id="big-icon" src="huge"/><text>Go</text></button>
          <toolbar><button id="t"><svg id="t-icon" src="huge"/></button></toolbar>
          <context-menu id="m"><menu-item><svg src="huge"/><text>Open</text></menu-item></context-menu>
          <tree-view id="tree" style="width: 200; height: 100"/>
        </box>"#;
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    let mut w = rf_widgets::Widgets::new(&mut ui).unwrap();
    let mut model = rf_widgets::tree_view::TreeModel::default();
    model.add_with_icon(None, "Lamp", "huge");
    let tree = ui.find("tree").unwrap();
    w.set_tree_model(&mut ui, tree, model).unwrap();
    let frame = |ui: &mut Ui, w: &mut rf_widgets::Widgets| {
        for _ in 0..3 {
            ui.update(500.0, 400.0);
            w.frame(ui);
        }
        ui.update(500.0, 400.0);
    };
    frame(&mut ui, &mut w);
    let size = |ui: &Ui, id: &str| {
        let r = ui.screen_rect(ui.find(id).unwrap()).unwrap();
        (r.width, r.height)
    };
    let em = ui.layout(ui.find("b").unwrap()).unwrap().style.text.font_size;
    assert_eq!(size(&ui, "b-icon"), (em, em), "1em by default");
    assert_eq!(size(&ui, "big-icon"), (24.0, 24.0), "--rf-icon-size on the button");
    assert_eq!(size(&ui, "t-icon"), (16.0, 16.0), "a toolbar's icons are 16");
    assert!(size(&ui, "b").1 < 40.0, "the button stays small: {:?}", size(&ui, "b"));
    // a tree row's icon
    let ctx = ui.context();
    let ty = ctx.registry().find(ctx.intern("tree-icon")).unwrap();
    let icon = ctx.tree().iter().find(|n| n.ty == ty && ui.screen_rect(n.id).is_some()).map(|n| n.id).expect("a tree icon");
    let r = ui.screen_rect(icon).unwrap();
    assert_eq!((r.width, r.height), (16.0, 16.0));
    // the menu's row: its icon fits too
    let menu = ui.find("m").unwrap();
    w.open_context_menu(&mut ui, menu, 10.0, 10.0).unwrap();
    frame(&mut ui, &mut w);
    let popup = w.popup_node().expect("the menu shows");
    let ctx = ui.context();
    let icons: Vec<_> = ctx.tree().iter().filter(|n| ui.has_class(n.id, "popup-icon") && ctx.tree().is_ancestor(popup, n.id)).map(|n| n.id).collect();
    assert_eq!(icons.len(), 1, "the row shows the item's icon");
    let r = ui.screen_rect(icons[0]).unwrap();
    assert!(r.width <= 16.0 && r.height <= 16.0, "a menu row's icon: {r:?}");
    let _ = ui.render(500, 400, 1.0);
    assert!(ui.take_warnings().is_empty());
}
