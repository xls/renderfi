//! The zoom of the node graph and its controls, as React Flow's: the
//! buttons glide about the middle, the wheel and a pinch zoom about the
//! pointer, "show all" leaves room, and the grid, the minimap and the
//! edge labels stay with the view.

use renderfi::{Action, Cmd, Input, Key, Modifiers, NodeId, PinchPhase, PointerButton, Rect, Ui, Value};
use rf_nodegraph::{PointInfo, PointSpace, ViewInfo, ViewMode, Viewport};

const W: f32 = 600.0;
const H: f32 = 400.0;

const PAGE: &str = r##"
<box style="width: 600; height: 400">
  <node-graph id="g" grid-size="20" style="width: 600; height: 400">
    <graph-node id="a" x="20" y="20"><text class="node-title">A</text>
      <box class="node-row"><text class="grow">Out</text><node-port id="a-out" name="out" side="right"/></box></graph-node>
    <graph-node id="b" x="300" y="120"><text class="node-title">B</text>
      <box class="node-row"><node-port id="b-in" name="in" side="left"/><text>In</text></box></graph-node>
    <graph-edge id="e" from="a.out" to="b.in" kind="smooth"><box id="label" style="width: 60; height: 20"/></graph-edge>
    <graph-minimap id="map"/>
    <graph-controls id="controls" place="bottom-left"/>
  </node-graph>
</box>"##;

fn setup_with(page: &str) -> (Ui, NodeId) {
    let mut ui = Ui::with_threads(1);
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).unwrap();
    rf_nodegraph::install(&mut ui).unwrap();
    let root = ui.load_markup(page).unwrap_or_else(|e| panic!("{e:?}"));
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(W, H);
    ui.display_list();
    let g = ui.find("g").unwrap();
    (ui, g)
}

fn setup() -> (Ui, NodeId) {
    setup_with(PAGE)
}

fn frame(ui: &mut Ui) {
    ui.update(W, H);
    ui.display_list();
}

/// Let the clock run for `seconds`, a frame each 1/60 s.
fn run(ui: &mut Ui, seconds: f64) {
    let end = ui.now() + seconds;
    while ui.now() < end {
        ui.set_time(ui.now() + 1.0 / 60.0);
        frame(ui);
    }
}

fn view(ui: &mut Ui, g: NodeId) -> Viewport {
    rf_nodegraph::view(ui, g).unwrap()
}

/// The buttons of the controls: zoom in, zoom out, show all, lock.
fn buttons(ui: &Ui) -> Vec<NodeId> {
    ui.context().node(ui.find("controls").unwrap()).unwrap().children.clone()
}

fn mid_of(ui: &Ui, n: NodeId) -> (f32, f32) {
    let r = ui.screen_rect(n).unwrap();
    (r.x + r.width / 2.0, r.y + r.height / 2.0)
}

fn click(ui: &mut Ui, at: (f32, f32)) -> Vec<Action> {
    let mut out = ui.input(Input::PointerMove { x: at.0, y: at.1 });
    out.extend(ui.input(Input::PointerDown { x: at.0, y: at.1, button: PointerButton::Primary, mods: Modifiers::default() }));
    out.extend(ui.input(Input::PointerUp { x: at.0, y: at.1, button: PointerButton::Primary }));
    frame(ui);
    out
}

fn flag(ui: &Ui, n: NodeId, prop: &str) -> bool {
    matches!(ui.get(n, prop), Ok(Value::Bool(true)))
}

fn graph_point(ui: &mut Ui, g: NodeId, x: f32, y: f32) -> (f32, f32) {
    rf_nodegraph::convert_point(ui, g, &PointInfo { space: PointSpace::ScreenToGraph, x, y }).unwrap()
}

fn close(a: (f32, f32), b: (f32, f32), d: f32) -> bool {
    (a.0 - b.0).abs() <= d && (a.1 - b.1).abs() <= d
}

#[test]
fn the_controls_are_a_column_of_square_icon_buttons_in_the_corner() {
    let (ui, _g) = setup();
    let b = buttons(&ui);
    assert_eq!(b.len(), 4, "zoom in, zoom out, show all, lock");
    let words: Vec<String> = b.iter().map(|&n| ui.get(n, "do").unwrap().as_str().unwrap().to_string()).collect();
    assert_eq!(words, ["zoom-in", "zoom-out", "fit", "lock"]);
    let rects: Vec<Rect> = b.iter().map(|&n| ui.screen_rect(n).unwrap()).collect();
    for (k, r) in rects.iter().enumerate() {
        assert_eq!((r.width, r.height), (28.0, 28.0), "button {k} is a square: {r:?}");
        // each holds an icon
        let icon = ui.context().node(b[k]).unwrap().children[0];
        let i = ui.screen_rect(icon).unwrap();
        assert_eq!((i.width, i.height), (14.0, 14.0), "the icon of button {k}");
        assert!(close((i.x + 7.0, i.y + 7.0), (r.x + 14.0, r.y + 14.0), 0.6), "the icon is in the middle of button {k}");
    }
    // one column, one under the other
    for w in rects.windows(2) {
        assert_eq!(w[0].x, w[1].x);
        assert!((w[1].y - (w[0].y + w[0].height)).abs() < 0.01, "{w:?}");
    }
    // bottom left, inside the gap; the box around them has a border of 1
    let c = ui.screen_rect(ui.find("controls").unwrap()).unwrap();
    assert_eq!((c.x, c.y + c.height), (10.0, H - 10.0), "{c:?}");
    assert_eq!(c.width, 30.0);
    // each is a Tab stop with a name and a tooltip
    for &n in &b {
        assert!(flag(&ui, n, "focusable"));
        assert!(!ui.get(n, "label").unwrap().as_str().unwrap().is_empty());
        assert!(!ui.get(n, "tooltip").unwrap().as_str().unwrap().is_empty());
    }
}

#[test]
fn the_buttons_zoom_about_the_middle_by_one_point_two_and_glide() {
    let (mut ui, g) = setup();
    let middle = graph_point(&mut ui, g, W / 2.0, H / 2.0);
    let b = buttons(&ui);
    let p = mid_of(&ui, b[0]);
    click(&mut ui, p);
    // it glides: not there at once, there after a short time
    let start = view(&mut ui, g).zoom;
    assert!(start < 1.2, "the zoom glides: {start}");
    run(&mut ui, 0.1);
    let half = view(&mut ui, g).zoom;
    assert!(half > 1.0 && half < 1.2, "on the way: {half}");
    // the middle stays the middle on the way
    assert!(close(graph_point(&mut ui, g, W / 2.0, H / 2.0), middle, 0.01));
    run(&mut ui, 0.3);
    assert!((view(&mut ui, g).zoom - 1.2).abs() < 1e-5);
    assert!(!ui.is_animating(), "the glide ends");
    // a second and a third click while one glides go on from its end
    let p = mid_of(&ui, b[0]);
    click(&mut ui, p);
    run(&mut ui, 0.05);
    click(&mut ui, p);
    run(&mut ui, 0.5);
    assert!((view(&mut ui, g).zoom - 1.2f32.powi(3)).abs() < 1e-4, "{:?}", view(&mut ui, g));
    assert!(close(graph_point(&mut ui, g, W / 2.0, H / 2.0), middle, 0.01));
    // zoom out: the same steps back
    let p = mid_of(&ui, b[1]);
    for _ in 0..3 {
        click(&mut ui, p);
    }
    run(&mut ui, 0.5);
    assert!((view(&mut ui, g).zoom - 1.0).abs() < 1e-4);
    // the keys do the same
    ui.focus(Some(g));
    ui.input(Input::Key { key: Key::Char('+'), pressed: true, mods: Modifiers::default() });
    run(&mut ui, 0.5);
    assert!((view(&mut ui, g).zoom - 1.2).abs() < 1e-4);
}

#[test]
fn less_motion_zooms_at_once() {
    let (mut ui, g) = setup();
    ui.set_reduced_motion(true);
    frame(&mut ui);
    let p = mid_of(&ui, buttons(&ui)[0]);
    click(&mut ui, p);
    assert!((view(&mut ui, g).zoom - 1.2).abs() < 1e-5);
    assert!(!ui.is_animating());
    let p = mid_of(&ui, buttons(&ui)[2]);
    click(&mut ui, p);
    assert!(view(&mut ui, g).zoom < 1.2, "show all is there at once");
}

#[test]
fn enter_and_space_press_a_focused_button() {
    let (mut ui, g) = setup();
    let b = buttons(&ui);
    ui.focus(Some(b[0]));
    frame(&mut ui);
    assert_eq!(ui.focused(), Some(b[0]));
    // the focus ring shows (focus from the keyboard or from code)
    let style = |ui: &Ui, n: NodeId, name: &str| ui.computed_style(n).into_iter().find(|(k, _)| &**k == name).map(|(_, v)| v).unwrap_or_default();
    assert_eq!(style(&ui, b[0], "outline-width"), "2", "{:?}", ui.computed_style(b[0]));
    assert_ne!(style(&ui, b[1], "outline-width"), "2");
    ui.input(Input::Key { key: Key::Enter, pressed: true, mods: Modifiers::default() });
    run(&mut ui, 0.5);
    assert!((view(&mut ui, g).zoom - 1.2).abs() < 1e-4);
    ui.input(Input::Key { key: Key::Char(' '), pressed: true, mods: Modifiers::default() });
    run(&mut ui, 0.5);
    assert!((view(&mut ui, g).zoom - 1.44).abs() < 1e-4);
    // the button actions stay inside: the app sees the view change only
    ui.focus(Some(b[1]));
    let out = ui.input(Input::Key { key: Key::Enter, pressed: true, mods: Modifiers::default() });
    assert!(out.iter().all(|a| !a.name.starts_with("graph:")), "{out:?}");
}

#[test]
fn the_zoom_buttons_are_disabled_at_the_limits() {
    let page = PAGE.replace("grid-size=\"20\"", "grid-size=\"20\" min-zoom=\"0.5\" max-zoom=\"2\"");
    let (mut ui, g) = setup_with(&page);
    let b = buttons(&ui);
    assert!(!flag(&ui, b[0], "disabled") && !flag(&ui, b[1], "disabled"));
    let p = mid_of(&ui, b[0]);
    for _ in 0..6 {
        click(&mut ui, p);
        run(&mut ui, 0.3);
    }
    assert_eq!(view(&mut ui, g).zoom, 2.0, "clamped");
    assert!(flag(&ui, b[0], "disabled"), "no zoom in at the largest zoom");
    assert!(!flag(&ui, b[1], "disabled"));
    // a click on the disabled button does nothing
    let before = view(&mut ui, g);
    click(&mut ui, p);
    run(&mut ui, 0.3);
    assert_eq!(view(&mut ui, g), before);
    let p = mid_of(&ui, b[1]);
    for _ in 0..10 {
        click(&mut ui, p);
        run(&mut ui, 0.3);
    }
    assert_eq!(view(&mut ui, g).zoom, 0.5);
    assert!(flag(&ui, b[1], "disabled") && !flag(&ui, b[0], "disabled"));
    // a zoom from code shows too
    rf_nodegraph::set_view(&mut ui, g, &ViewInfo { mode: ViewMode::Set, zoom: 1.0, ..ViewInfo::default() });
    frame(&mut ui);
    assert!(!flag(&ui, b[0], "disabled") && !flag(&ui, b[1], "disabled"));
}

#[test]
fn the_lock_makes_the_graph_readonly_and_back() {
    let (mut ui, g) = setup();
    let lock = buttons(&ui)[3];
    let p = mid_of(&ui, lock);
    click(&mut ui, p);
    assert!(flag(&ui, g, "readonly"));
    assert!(flag(&ui, lock, "checked"), "the lock shows that it is on");
    // a drag on a node does not move it now
    let a = mid_of(&ui, ui.find("a").unwrap());
    ui.input(Input::PointerMove { x: a.0, y: a.1 - 8.0 });
    ui.input(Input::PointerDown { x: a.0, y: a.1 - 8.0, button: PointerButton::Primary, mods: Modifiers::default() });
    ui.input(Input::PointerMove { x: a.0 + 40.0, y: a.1 });
    let out = ui.input(Input::PointerUp { x: a.0 + 40.0, y: a.1, button: PointerButton::Primary });
    frame(&mut ui);
    assert!(rf_nodegraph::changes(&out).iter().all(|(_, c)| !matches!(c, rf_nodegraph::GraphChange::Move(_))));
    click(&mut ui, p);
    assert!(!flag(&ui, g, "readonly") && !flag(&ui, lock, "checked"));
    // the app sets readonly: the lock follows
    ui.set(g, "readonly", true).unwrap();
    frame(&mut ui);
    assert!(flag(&ui, lock, "checked"));
}

#[test]
fn the_wheel_zooms_about_the_pointer_in_proportion_and_within_the_limits() {
    let (mut ui, g) = setup();
    let at = (200.0, 150.0);
    ui.input(Input::PointerMove { x: at.0, y: at.1 });
    let under = graph_point(&mut ui, g, at.0, at.1);
    // the same factor for each pixel: two notches are one notch twice
    ui.input(Input::Wheel { dx: 0.0, dy: -48.0 });
    frame(&mut ui);
    let one = view(&mut ui, g).zoom;
    assert!(one > 1.1 && one < 1.15, "one notch: {one}");
    ui.input(Input::Wheel { dx: 0.0, dy: -48.0 });
    frame(&mut ui);
    assert!((view(&mut ui, g).zoom - one * one).abs() < 1e-4);
    assert!(close(graph_point(&mut ui, g, at.0, at.1), under, 0.01), "the point under the pointer stays");
    // small touchpad steps add up to the same
    rf_nodegraph::set_view(&mut ui, g, &ViewInfo { mode: ViewMode::Set, zoom: 1.0, ..ViewInfo::default() });
    for _ in 0..8 {
        ui.input(Input::Wheel { dx: 0.0, dy: -6.0 });
    }
    frame(&mut ui);
    assert!((view(&mut ui, g).zoom - one).abs() < 1e-4);
    // one huge step does not jump far
    rf_nodegraph::set_view(&mut ui, g, &ViewInfo { mode: ViewMode::Set, zoom: 1.0, ..ViewInfo::default() });
    ui.input(Input::Wheel { dx: 0.0, dy: -5000.0 });
    frame(&mut ui);
    let z = view(&mut ui, g).zoom;
    assert!(z > 1.3 && z < 1.5, "{z}");
    // within the limits, and the point under the pointer stays there too
    for _ in 0..40 {
        ui.input(Input::Wheel { dx: 0.0, dy: -150.0 });
    }
    frame(&mut ui);
    assert_eq!(view(&mut ui, g).zoom, 4.0);
    for _ in 0..80 {
        ui.input(Input::Wheel { dx: 0.0, dy: 150.0 });
    }
    frame(&mut ui);
    assert!((view(&mut ui, g).zoom - 0.05).abs() < 1e-6);
    // a pinch of a touchpad that comes as Ctrl + wheel (a browser) counts more
    rf_nodegraph::set_view(&mut ui, g, &ViewInfo { mode: ViewMode::Set, zoom: 1.0, ..ViewInfo::default() });
    ui.set_modifiers(Modifiers { ctrl: true, ..Modifiers::default() });
    ui.input(Input::Wheel { dx: 0.0, dy: -4.8 });
    frame(&mut ui);
    assert!((view(&mut ui, g).zoom - one).abs() < 1e-3, "{:?}", view(&mut ui, g));
}

#[test]
fn a_pinch_zooms_about_the_fingers() {
    let (mut ui, g) = setup();
    let at = (420.0, 260.0);
    ui.input(Input::PointerMove { x: at.0, y: at.1 });
    let under = graph_point(&mut ui, g, at.0, at.1);
    let pinch = |ui: &mut Ui, scale: f32, phase: PinchPhase| ui.input(Input::Pinch { x: at.0, y: at.1, scale, rotation: 0.0, phase });
    pinch(&mut ui, 1.0, PinchPhase::Begin);
    let out = pinch(&mut ui, 1.5, PinchPhase::Change);
    assert!(out.iter().all(|a| !a.name.starts_with("graph:")), "the pinch stays inside: {out:?}");
    pinch(&mut ui, 1.2, PinchPhase::Change);
    frame(&mut ui);
    assert!((view(&mut ui, g).zoom - 1.8).abs() < 1e-4, "{:?}", view(&mut ui, g));
    assert!(close(graph_point(&mut ui, g, at.0, at.1), under, 0.01));
    pinch(&mut ui, 1.0, PinchPhase::End);
}

#[test]
fn show_all_leaves_room_and_glides() {
    let (mut ui, g) = setup();
    rf_nodegraph::set_view(&mut ui, g, &ViewInfo { mode: ViewMode::Set, pan_x: -500.0, pan_y: 300.0, zoom: 0.3, ..ViewInfo::default() });
    frame(&mut ui);
    let p = mid_of(&ui, buttons(&ui)[2]);
    click(&mut ui, p);
    assert!(view(&mut ui, g).zoom < 0.31, "it glides");
    run(&mut ui, 0.5);
    for id in ["a", "b"] {
        let r = ui.screen_rect(ui.find(id).unwrap()).unwrap();
        assert!(r.x >= 39.0 && r.y >= 39.0 && r.x + r.width <= W - 39.0 && r.y + r.height <= H - 39.0, "{id}: {r:?}");
    }
    // show all does not zoom in past 1 for a small graph
    assert!(view(&mut ui, g).zoom <= 1.0);
}

#[test]
fn a_double_click_on_the_background_zooms_in_about_the_pointer() {
    let (mut ui, g) = setup();
    let at = (500.0, 60.0);
    let under = graph_point(&mut ui, g, at.0, at.1);
    click(&mut ui, at);
    ui.set_time(0.1);
    click(&mut ui, at);
    run(&mut ui, 0.5);
    assert!((view(&mut ui, g).zoom - 2.0).abs() < 1e-4);
    assert!(close(graph_point(&mut ui, g, at.0, at.1), under, 0.01));
    // two clicks far apart in time are two clicks
    ui.set_time(5.0);
    click(&mut ui, at);
    ui.set_time(6.0);
    click(&mut ui, at);
    run(&mut ui, 0.5);
    assert!((view(&mut ui, g).zoom - 2.0).abs() < 1e-4);
}

/// The places of the grid dots in the display list (their middles).
fn dots(ui: &mut Ui) -> Vec<(f32, f32)> {
    fn walk(cmds: &[Cmd], out: &mut Vec<(f32, f32)>) {
        for c in cmds {
            match c {
                Cmd::Rect { rect, .. } if rect.width == 2.0 && rect.height == 2.0 => out.push((rect.x + 1.0, rect.y + 1.0)),
                Cmd::List { list, .. } => walk(&list.cmds, out),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(&ui.display_list().cmds, &mut out);
    out
}

#[test]
fn the_grid_and_the_minimap_stay_with_the_view() {
    let (mut ui, g) = setup();
    for zoom in [1.0, 1.7, 0.6, 2.9] {
        rf_nodegraph::set_view(&mut ui, g, &ViewInfo { mode: ViewMode::Set, pan_x: 33.3, pan_y: -12.7, zoom, ..ViewInfo::default() });
        frame(&mut ui);
        let v = view(&mut ui, g);
        let d = dots(&mut ui);
        assert!(!d.is_empty(), "the grid is drawn at zoom {zoom}");
        // each dot is on a grid point of the graph (within the rounding to pixels)
        for &(x, y) in &d {
            let (gx, gy) = v.to_plane(x, y);
            let off = |p: f32| ((p / 20.0).round() * 20.0 - p).abs() * v.zoom;
            assert!(off(gx) <= 0.51 && off(gy) <= 0.51, "zoom {zoom}: dot at {x},{y} is {gx},{gy} in the graph");
        }
    }
}

#[test]
fn the_minimap_shows_the_part_in_view_of_a_graph_with_a_border() {
    let page = PAGE.replace("style=\"width: 600; height: 400\">\n    <graph-node", "style=\"width: 600; height: 400; border: 5px solid #888; padding: 7\">\n    <graph-node");
    let (mut ui, g) = setup_with(&page);
    rf_nodegraph::set_view(&mut ui, g, &ViewInfo { mode: ViewMode::Set, pan_x: 40.0, pan_y: 10.0, zoom: 1.5, ..ViewInfo::default() });
    frame(&mut ui);
    // the box the minimap draws: the last border it paints
    let map = ui.find("map").unwrap();
    let content = ui.layout(g).unwrap().content;
    let v = view(&mut ui, g);
    let seen = v.visible(content.width, content.height);
    let list = ui.display_list();
    fn borders(cmds: &[Cmd], out: &mut Vec<Rect>) {
        for c in cmds {
            match c {
                Cmd::Border { rect, .. } => out.push(*rect),
                Cmd::List { list, .. } => borders(&list.cmds, out),
                _ => {}
            }
        }
    }
    let mut b = Vec::new();
    borders(&list.cmds, &mut b);
    let r = ui.screen_rect(map).unwrap();
    let inside: Vec<Rect> = b.into_iter().filter(|x| x.x > r.x && x.y > r.y && x.x + x.width < r.x + r.width && x.y + x.height < r.y + r.height).collect();
    let shown = *inside.last().expect("the view box of the minimap");
    // the same shape as the part in view (the border of the graph is not in it)
    let ratio = |w: f32, h: f32| w / h;
    assert!((ratio(shown.width, shown.height) - ratio(seen.width, seen.height)).abs() < 0.01, "{shown:?} for {seen:?}");
}

#[test]
fn an_edge_label_stays_in_the_middle_of_its_wire_and_scales_with_the_zoom() {
    let (mut ui, g) = setup();
    let label = ui.find("label").unwrap();
    let at = |ui: &mut Ui| {
        let r = ui.screen_rect(label).unwrap();
        (r.x + r.width / 2.0, r.y + r.height / 2.0, r.width)
    };
    let (x, y, w) = at(&mut ui);
    assert_eq!(w, 60.0);
    // the middle of a smooth step wire from a.out to b.in: halfway in x and y
    let (pa, pb) = (mid_of(&ui, ui.find("a-out").unwrap()), mid_of(&ui, ui.find("b-in").unwrap()));
    let middle = graph_point(&mut ui, g, x, y);
    let want = graph_point(&mut ui, g, (pa.0 + pb.0) / 2.0, (pa.1 + pb.1) / 2.0);
    assert!(close(middle, want, 4.0), "label at {middle:?}, wire middle {want:?}");
    for zoom in [2.0, 0.5] {
        let c = (W / 2.0, H / 2.0);
        rf_nodegraph::set_view(&mut ui, g, &ViewInfo { mode: ViewMode::Set, pan_x: c.0 - c.0 * zoom, pan_y: c.1 - c.1 * zoom, zoom, ..ViewInfo::default() });
        frame(&mut ui);
        let (x, y, w) = at(&mut ui);
        assert!((w - 60.0 * zoom).abs() < 0.01, "the label scales: {w} at {zoom}");
        assert!(close(graph_point(&mut ui, g, x, y), middle, 0.01), "and stays on the same graph point");
    }
}

#[test]
fn far_away_boxes_do_not_flicker_at_the_detail_limit() {
    let (mut ui, g) = setup();
    let glyphs = |ui: &mut Ui| {
        fn walk(cmds: &[Cmd]) -> usize {
            cmds.iter()
                .map(|c| match c {
                    Cmd::Glyphs { .. } => 1,
                    Cmd::List { list, .. } => walk(&list.cmds),
                    _ => 0,
                })
                .sum()
        }
        walk(&ui.display_list().cmds)
    };
    let set = |ui: &mut Ui, zoom: f32| {
        rf_nodegraph::set_view(ui, g, &ViewInfo { mode: ViewMode::Set, zoom, ..ViewInfo::default() });
        ui.update(W, H);
    };
    // the default detail-zoom is 0.35: below it, boxes
    set(&mut ui, 0.34);
    assert_eq!(glyphs(&mut ui), 0, "boxes");
    // a zoom that goes up and down at the limit stays boxes
    for zoom in [0.351, 0.349, 0.36, 0.345, 0.37] {
        set(&mut ui, zoom);
        assert_eq!(glyphs(&mut ui), 0, "still boxes at {zoom}");
    }
    // clearly above: nodes again, and they stay nodes a little below
    set(&mut ui, 0.4);
    let nodes = glyphs(&mut ui);
    assert!(nodes > 0);
    for zoom in [0.351, 0.36, 0.352] {
        set(&mut ui, zoom);
        assert_eq!(glyphs(&mut ui), nodes, "still nodes at {zoom}");
    }
    set(&mut ui, 0.3);
    assert_eq!(glyphs(&mut ui), 0);
}

