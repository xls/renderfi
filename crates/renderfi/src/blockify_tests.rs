//! CSS blockification with the HTML preset: an inline element (a span, a
//! link, a label ...) that is a child of a flex or grid container is an
//! item with its own box, and loose text there is an anonymous item.
//! Inline formatting in a block stays as it is.

use crate::*;

/// A span among boxes is a text node of its own, with a box inside; a
/// text elsewhere changes: an update equals a full one.
#[test]
fn a_span_among_boxes_with_a_box_inside_updates_like_a_full_layout() {
    let mut uis = [crate::incremental_tests::new_ui(), crate::incremental_tests::new_ui()];
    for ui in uis.iter_mut() {
        let root = ui.context().root().unwrap();
        let add = |ui: &mut Ui, parent: NodeId, at: usize, kind: &str, class: &str, word: &str| {
            let c = ui.context_mut().create(kind).unwrap();
            ui.set(c, "class", class).unwrap();
            if kind != "box" {
                ui.set(c, "text", word).unwrap();
            }
            ui.insert_child(parent, at, c).unwrap();
            c
        };
        let t = add(ui, root, 3, "text", "theme", "x y z");
        let t2 = add(ui, t, 6, "text", "under", "fi ffl 0123");
        let i = add(ui, t2, 6, "i", "fit", "ok done");
        ui.insert_child(root, 2, i).unwrap();
        add(ui, i, 1, "box", "tip", "");
        ui.toggle_class(t, "fit").unwrap();
        ui.update(480.0, 600.0);
        add(ui, t, 6, "span", "gen", "a longer line of text that wraps in a narrow box");
    }
    let [inc, full] = &mut uis;
    inc.update(480.0, 600.0);
    full.frame.invalidate();
    full.update(480.0, 600.0);
    crate::incremental_tests::assert_same(inc, full, "after the new span");
}

/// A positioned span in a flex button is an item of its own, out of flow (a
/// notification dot). Chromium: the dot at 28, -6 in a 32 px button.
#[test]
fn a_positioned_span_in_a_flex_button_is_an_item() {
    let ui = load(
        r#"<link rel="preset" href="html"><body style="margin: 0">
          <style>.dot { position: absolute; top: -6px; right: -6px; width: 10px; height: 10px; border-radius: 999px; background: red }</style>
          <div><button id="b" style="position: relative; width: 32px; height: 32px; padding: 0; border-width: 0"><img src="x" width="20" height="20"><span id="d1" class="dot"></span></button></div>
        </body>"#,
        300.0,
        200.0,
    );
    assert_eq!(rect(&ui, "b"), (0.0, 0.0, 32.0, 32.0));
    assert_eq!(rect(&ui, "d1"), (28.0, -6.0, 10.0, 10.0));
}

fn load(src: &str, w: f32, h: f32) -> Ui {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(src).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(w, h);
    ui
}

fn rect(ui: &Ui, id: &str) -> (f32, f32, f32, f32) {
    let r = ui.layout(ui.find(id).unwrap_or_else(|| panic!("no #{id}"))).unwrap().rect;
    (r.x, r.y, r.width, r.height)
}

fn type_name(ui: &Ui, node: NodeId) -> String {
    let n = ui.context().node(node).unwrap();
    ui.context().atom_name(ui.context().registry().get(n.ty).unwrap().name).unwrap().to_string()
}

#[test]
fn a_span_in_a_flex_container_has_its_own_box() {
    let ui = load(r#"<link rel="preset" href="html"><body style="margin: 0"><div id="row" style="display: flex"><span id="s" style="width: 40px; height: 40px; background: red"></span></div></body>"#, 300.0, 200.0);
    assert_eq!(rect(&ui, "s"), (0.0, 0.0, 40.0, 40.0));
    assert_eq!(rect(&ui, "row").3, 40.0);
}

#[test]
fn a_span_with_flex_1_takes_the_room_left_by_a_button() {
    let ui = load(
        r#"<link rel="preset" href="html"><body style="margin: 0"><div id="row" style="display: flex; width: 372px"><span id="s" style="flex: 1; min-width: 0">a@b.c</span><button id="b">Change</button></div></body>"#,
        600.0,
        200.0,
    );
    let (s, b) = (rect(&ui, "s"), rect(&ui, "b"));
    assert!(b.2 > 20.0, "{b:?}");
    assert_eq!(s.0, 0.0);
    assert!((s.2 + b.2 - 372.0).abs() < 0.01, "the span takes what the button leaves: {s:?} {b:?}");
    assert!((b.0 + b.2 - 372.0).abs() < 0.01, "the button is at the right edge: {b:?}");
    // the span shows its text
    assert!(ui.layout(ui.find("s").unwrap()).unwrap().text.is_some());
}

#[test]
fn a_span_in_a_column_keeps_its_margin() {
    let ui = load(
        r#"<link rel="preset" href="html"><body style="margin: 0"><div style="display: flex; flex-direction: column"><span id="s" style="margin-bottom: 8px">Email</span><div id="d" style="height: 10px"></div></div></body>"#,
        300.0,
        200.0,
    );
    let (s, d) = (rect(&ui, "s"), rect(&ui, "d"));
    assert!(s.3 > 10.0);
    assert_eq!(d.1, s.1 + s.3 + 8.0, "{s:?} {d:?}");
}

#[test]
fn spans_in_a_grid_label_are_grid_items() {
    let mut src = String::from(r#"<link rel="preset" href="html"><body style="margin: 0"><label id="l" style="display: grid; grid-template-columns: repeat(6, 1fr); width: 300px">"#);
    for k in 0..6 {
        src.push_str(&format!("\n  <span id=\"c{k}\" style=\"height: 30px\">{k}</span>"));
    }
    src.push_str("\n</label></body>");
    let ui = load(&src, 400.0, 200.0);
    for k in 0..6 {
        assert_eq!(rect(&ui, &format!("c{k}")), (50.0 * k as f32, 0.0, 50.0, 30.0), "cell {k}");
    }
    assert_eq!(rect(&ui, "l").3, 30.0);
}

#[test]
fn loose_text_in_a_flex_container_is_an_anonymous_item() {
    let ui = load(r#"<link rel="preset" href="html"><body style="margin: 0"><div id="row" style="display: flex; gap: 10px">Total: <b id="b" style="width: 50px">12</b></div></body>"#, 400.0, 200.0);
    let b = rect(&ui, "b");
    assert_eq!(b.2, 50.0);
    assert!(b.0 > 20.0, "after the text and the gap: {b:?}");
}

#[test]
fn inline_formatting_in_a_block_stays() {
    let ui = load(r#"<link rel="preset" href="html"><body style="margin: 0"><div id="d"><span id="s" style="width: 40px; height: 40px">A</span> <span id="t">B</span></div><p id="p">x <b id="b">y</b></p></body>"#, 300.0, 200.0);
    // spans in a paragraph are pieces of its text
    let p = ui.context().node(ui.find("p").unwrap()).unwrap();
    assert_eq!(type_name(&ui, p.children[1]), "b");
    assert!(ui.layout(ui.find("b").unwrap()).unwrap().is_span);
    // a span alone in a block is a piece of an anonymous text: width and height do nothing
    assert!(ui.layout(ui.find("s").unwrap()).unwrap().is_span);
}

#[test]
fn show_and_repeat_are_transparent_for_blockification() {
    let src = r#"<link rel="preset" href="html"><body style="margin: 0">
      <button id="btn" style="display: inline-flex; gap: 4px"><show when={!busy}><svg id="icon" viewBox="0 0 10 10" width="15" height="15"><rect width="10" height="10"/></svg><span id="label">{label}</span></show></button>
      <div id="row" style="display: flex"><repeat each={rows}><span class="cell" style="width: 30px">{item.name}</span></repeat></div>
      <div id="block"><show when={!busy}>Hello <b id="hb">there</b></show></div>
    </body>"#;
    let mut ui = Ui::with_threads(1);
    ui.set_data("busy", false);
    ui.set_data("label", "Send");
    ui.set_list("rows", rows());
    let root = ui.load_markup(src).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let label = ui.layout(ui.find("label").unwrap()).unwrap();
    assert!(label.rect.width > 10.0 && label.rect.height > 10.0, "{:?}", label.rect);
    assert!(label.text.is_some(), "the span shows its text");
    let icon = rect(&ui, "icon");
    assert!((label.rect.x - (icon.0 + icon.2 + 4.0)).abs() < 0.01, "an item after the icon: {icon:?} {:?}", label.rect);
    // the cells of the repeat are flex items 30 px wide
    let cells: Vec<NodeId> = ui.context().tree().iter().filter(|n| ui.has_class(n.id, "cell")).map(|n| n.id).collect();
    assert_eq!(cells.len(), 2);
    let xs: Vec<(f32, f32)> = cells.iter().map(|&c| ui.layout(c).map(|l| (l.rect.x, l.rect.width)).unwrap()).collect();
    assert_eq!(xs, [(0.0, 30.0), (30.0, 30.0)]);
    // loose text in a show in a block flows with the span
    assert!(ui.layout(ui.find("hb").unwrap()).unwrap().is_span);
    // the condition flips: incremental equals a full build
    for busy in [true, false, true, false] {
        ui.set_data("busy", busy);
        ui.update(400.0, 300.0);
        let mut full = Ui::with_threads(1);
        full.set_data("busy", busy);
        full.set_data("label", "Send");
        full.set_list("rows", rows());
        let r = full.load_markup(src).unwrap();
        full.set_root(r).unwrap();
        full.update(400.0, 300.0);
        assert_eq!(strip_ids(&ui.dump_tree()), strip_ids(&full.dump_tree()), "busy = {busy}");
    }
}

/// An empty span with a size in a flex row is an item of that size (the
/// parts of a progress bar).
#[test]
fn an_empty_span_with_a_size_in_a_flex_row_is_an_item() {
    let ui = load(
        r#"<link rel="preset" href="html"><body style="margin: 0">
          <style>.bar { display: flex; gap: 2px } .seg { width: 19px; height: 4px; background: red }</style>
          <div class="bar" id="bar">
            <span id="a" style="width: 19px; height: 4px"></span>
            <span id="b" class="seg"></span>
            <span id="c" class="seg"></span>
          </div>
        </body>"#,
        300.0,
        200.0,
    );
    assert_eq!(rect(&ui, "a"), (0.0, 0.0, 19.0, 4.0));
    assert_eq!(rect(&ui, "b"), (21.0, 0.0, 19.0, 4.0));
    assert_eq!(rect(&ui, "c"), (42.0, 0.0, 19.0, 4.0));
    assert_eq!(rect(&ui, "bar").3, 4.0);
}

/// A span with `display: flex` lays its children out as items: the empty
/// spans of a list in it are items of their size (a port's progress bar:
/// `<span class="pbar-segs">` with a `<repeat>` of segments in a header row).
#[test]
fn empty_spans_of_a_list_in_a_flex_span_are_items() {
    let mut ui = Ui::with_threads(1);
    ui.set_list("rows", (0..3).map(|i| Row::new(i.to_string()).with("i", i.to_string())).collect());
    let root = ui
        .load_markup(
            r#"<link rel="preset" href="html"><body style="margin: 0">
          <style>.segs { display: flex; gap: 2px; width: 100%; flex: 1; min-width: 0 } .seg { flex: 1; min-width: 0; height: 4px; background: red } .fixed { flex: none; width: 19px }</style>
          <div id="head" style="display: flex; width: 130px; align-items: center"><button style="width: 40px; height: 40px">x</button>
            <span class="segs" id="segs"><repeat each={rows}><span class="seg"></span></repeat></span>
            <span class="segs" id="segs2"><repeat each={rows} style="display: contents"><span class="seg fixed"></span></repeat></span>
          </div>
        </body>"#,
        )
        .unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(300.0, 200.0);
    let segs: Vec<(f32, f32, f32, f32)> = ui.select(".seg").unwrap().iter().map(|&n| ui.layout(n).unwrap().rect).map(|r| (r.x, r.y, r.width, r.height)).collect();
    assert_eq!(segs.len(), 6);
    let (s1, s2) = (rect(&ui, "segs"), rect(&ui, "segs2"));
    assert_eq!(s1.3, 4.0, "the first list is one line of segments: {s1:?}");
    // three segments share the first list's width; 19 px each in the second
    for (k, s) in segs.iter().enumerate() {
        assert_eq!(s.3, 4.0, "segment {k}: {s:?}");
        if k >= 3 {
            assert_eq!(s.2, 19.0, "segment {k}: {s:?}");
        }
    }
    assert!((segs[0].2 - (s1.2 - 4.0) / 3.0).abs() < 0.01, "{segs:?} in {s1:?}");
    assert!((segs[1].0 - segs[0].0 - segs[0].2 - 2.0).abs() < 0.01 && segs[4].0 - segs[3].0 == 21.0, "{segs:?}");
    assert_eq!(s2.3, 4.0, "{s2:?}");
}

/// The same spans as the browser wrote them (no repeat), in a flex span
/// in a block and in a flex row: one line of items of their size. (A flex
/// span in a line with words still flows in the line as text.)
#[test]
fn empty_spans_in_a_flex_span_in_a_block_are_items() {
    let ui = load(
        r#"<link rel="preset" href="html"><body style="margin: 0">
          <style>.segs { display: flex; gap: 2px; width: 100% } .seg { width: 19px; height: 4px; background: red }</style>
          <div id="block" style="width: 130px"><span class="segs" id="s1"><span class="seg" id="a1"></span><span class="seg" id="b1"></span></span></div>
          <div id="row" style="display: flex; width: 130px"><span class="segs" id="s2"><span class="seg" id="a2"></span> <span class="seg" id="b2"></span></span></div>
        </body>"#,
        300.0,
        200.0,
    );
    for k in ["1", "2"] {
        let (s, a, b) = (rect(&ui, &format!("s{k}")), rect(&ui, &format!("a{k}")), rect(&ui, &format!("b{k}")));
        assert_eq!((a.2, a.3, b.2, b.3), (19.0, 4.0, 19.0, 4.0), "{k}: {a:?} {b:?}");
        assert_eq!((b.0 - a.0, b.1 - a.1), (21.0, 0.0), "{k}: one row, gap 2");
        assert_eq!((s.2, s.3), (130.0, 4.0), "{k}: the flex span is a block of the row's height: {s:?}");
    }
}

/// A positioned span in a block (not a flex or grid container) beside
/// other blocks is out of flow: a box of its own text's size, placed
/// against its containing block, as CSS blockifies it. Chromium: the
/// corner label at 16, 12; the badge at the bottom right.
#[test]
fn a_positioned_span_in_a_block_is_a_box_out_of_flow() {
    let ui = load(
        r#"<link rel="preset" href="html"><body style="margin: 0; font-size: 12px">
          <style>
            .head { position: relative; width: 320px; height: 213px }
            .corner { position: absolute; top: 12px; left: 16px }
            .pic { position: absolute; inset: 0 }
            .badge { position: absolute; right: 4px; bottom: 4px; width: 18px; height: 18px; background: red }
          </style>
          <div class="head" id="head"><span class="pic" id="pic"></span><span class="corner" id="corner">Season 7</span><span class="badge" id="badge"></span><div id="big" style="height: 40px">Big</div></div>
        </body>"#,
        400.0,
        300.0,
    );
    let (x, y, w, h) = rect(&ui, "corner");
    assert_eq!((x, y), (16.0, 12.0));
    assert!(w > 20.0 && w < 80.0, "as wide as its text: {w}");
    assert!(h > 10.0 && h < 20.0, "one line high: {h}");
    assert_eq!(rect(&ui, "badge"), (298.0, 191.0, 18.0, 18.0));
    assert_eq!(rect(&ui, "pic"), (0.0, 0.0, 320.0, 213.0), "inset: 0 fills the head");
    // the blocks do not move for them
    assert_eq!(rect(&ui, "big").1, 0.0);
    assert_eq!(rect(&ui, "head").3, 213.0);
}

/// A span that becomes positioned and back, a positioned span that comes
/// and goes: an update equals a full build.
#[test]
fn positioned_spans_in_a_block_update_like_a_full_build() {
    const PAGE: &str = r#"<link rel="preset" href="html"><body style="margin: 0">
      <style>.abs { position: absolute; top: 5px; left: 7px } .fix { position: fixed; right: 0; bottom: 0; width: 10px; height: 10px }</style>
      <div id="a" style="width: 200px"><span id="s1">one</span><div>block</div><span id="s2" class="abs">two</span></div>
      <div id="b">some words <span id="s3">and a span</span> in a line</div>
    </body>"#;
    let steps: Vec<Step> = vec![
        Box::new(|ui| drop(ui.toggle_class(ui.find("s1").unwrap(), "abs"))),
        Box::new(|ui| drop(ui.toggle_class(ui.find("s2").unwrap(), "abs"))),
        Box::new(|ui| drop(ui.toggle_class(ui.find("s2").unwrap(), "fix"))),
        Box::new(|ui| drop(ui.toggle_class(ui.find("s3").unwrap(), "abs"))),
        Box::new(|ui| drop(ui.toggle_class(ui.find("s1").unwrap(), "abs"))),
        Box::new(|ui| {
            let s = ui.add(None, "span", "").unwrap();
            ui.add_class(s, "abs").unwrap();
            ui.set(s, "text", "new").unwrap();
            let t = ui.context().node(ui.find("s1").unwrap()).unwrap().parent.unwrap();
            ui.insert_child(t, 0, s).unwrap();
        }),
        Box::new(|ui| ui.destroy(ui.find("s1").unwrap()).unwrap()),
        Box::new(|ui| drop(ui.toggle_class(ui.find("s3").unwrap(), "abs"))),
        Box::new(|ui| drop(ui.toggle_class(ui.find("a").unwrap(), "abs"))),
    ];
    let mut inc = load(PAGE, 400.0, 300.0);
    let mut full = load(PAGE, 400.0, 300.0);
    for (k, step) in steps.iter().enumerate() {
        step(&mut inc);
        step(&mut full);
        inc.update(400.0, 300.0);
        full.frame.invalidate();
        full.update(400.0, 300.0);
        for n in inc.context().tree().iter().map(|n| n.id).collect::<Vec<_>>() {
            let (a, b) = (inc.layout(n), full.layout(n));
            assert_eq!(a.is_some(), b.is_some(), "step {k}: {n:?} has a layout");
            if let (Some(a), Some(b)) = (a, b) {
                assert_eq!(a.style, b.style, "step {k}: style of {n:?}");
                assert_eq!(a.rect, b.rect, "step {k}: rect of {n:?} ({})", type_name(&inc, n));
                assert_eq!(a.is_span, b.is_span, "step {k}: {n:?} is a span");
            }
        }
        assert_eq!(inc.dump_tree(), full.dump_tree(), "step {k}: dump");
        assert!(inc.display_list().flatten() == full.display_list().flatten(), "step {k}: display lists differ");
    }
}

fn rows() -> Vec<Row> {
    vec![Row::new("0").with("name", "a"), Row::new("1").with("name", "b")]
}

/// The dump without the names of inline pictures (a full build numbers them anew).
fn strip_ids(dump: &str) -> String {
    dump.lines().map(|l| l.split_whitespace().filter(|w| !w.starts_with("src=\"inline-svg:")).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join("\n")
}

/// A change made to both UIs.
type Step = Box<dyn Fn(&mut Ui)>;

#[test]
fn incremental_changes_equal_a_full_build() {
    const PAGE: &str = r#"<link rel="preset" href="html"><body style="margin: 0">
      <style>.flex { display: flex; gap: 6px } .grid { display: grid; grid-template-columns: 1fr 1fr } .wide { width: 70px; padding: 3px }</style>
      <div id="a">Some <span id="s1" class="wide">text</span> and <b>bold</b></div>
      <div id="b"><span id="s2" class="wide">alone</span><span id="s3">two</span></div>
      <label id="l"><span>x</span><span>y</span></label>
    </body>"#;
    let steps: Vec<Step> = vec![
        Box::new(|ui| drop(ui.toggle_class(ui.find("a").unwrap(), "flex"))),
        Box::new(|ui| drop(ui.toggle_class(ui.find("b").unwrap(), "grid"))),
        Box::new(|ui| drop(ui.toggle_class(ui.find("l").unwrap(), "flex"))),
        Box::new(|ui| {
            let s = ui.add(None, "span", "").unwrap();
            ui.set(s, "text", "new").unwrap();
            ui.add_class(s, "wide").unwrap();
            ui.insert_child(ui.find("l").unwrap(), 0, s).unwrap();
        }),
        Box::new(|ui| drop(ui.toggle_class(ui.find("a").unwrap(), "flex"))),
        Box::new(|ui| ui.destroy(ui.find("s3").unwrap()).unwrap()),
        Box::new(|ui| drop(ui.toggle_class(ui.find("l").unwrap(), "flex"))),
        Box::new(|ui| drop(ui.toggle_class(ui.find("b").unwrap(), "grid"))),
        Box::new(|ui| drop(ui.toggle_class(ui.find("b").unwrap(), "flex"))),
    ];
    let mut inc = load(PAGE, 400.0, 300.0);
    let mut full = load(PAGE, 400.0, 300.0);
    for (k, step) in steps.iter().enumerate() {
        step(&mut inc);
        step(&mut full);
        inc.update(400.0, 300.0);
        full.frame.invalidate();
        full.update(400.0, 300.0);
        for n in inc.context().tree().iter().map(|n| n.id).collect::<Vec<_>>() {
            let (a, b) = (inc.layout(n), full.layout(n));
            assert_eq!(a.is_some(), b.is_some(), "step {k}: {n:?} has a layout");
            if let (Some(a), Some(b)) = (a, b) {
                assert_eq!(a.style, b.style, "step {k}: style of {n:?}");
                assert_eq!(a.rect, b.rect, "step {k}: rect of {n:?} ({})", type_name(&inc, n));
                assert_eq!(a.is_span, b.is_span, "step {k}: {n:?} is a span");
            }
        }
        assert_eq!(inc.dump_tree(), full.dump_tree(), "step {k}: dump");
        assert!(inc.display_list().flatten() == full.display_list().flatten(), "step {k}: display lists differ");
    }
}

/// Random changes of display, spans and text in flex, grid and block
/// containers: an update after each equals a full layout.
#[test]
fn random_blockification_changes_equal_full_layouts() {
    for seed in [1u64, 2, 3] {
        let mut rng = rf_util::Rng::new(seed);
        const PAGE: &str = r#"<link rel="preset" href="html"><body style="margin: 0">
          <div id="c0">one <span>two</span></div><div id="c1"><span>a</span><span>b</span></div><label id="c2"><span>p</span> <span>q</span></label>
        </body>"#;
        let mut inc = load(PAGE, 300.0, 300.0);
        let mut full = load(PAGE, 300.0, 300.0);
        let displays = ["block", "flex", "grid", "inline", "inline-flex", "contents"];
        for k in 0..40 {
            let c = format!("c{}", rng.below(3));
            let op = rng.below(4);
            let d = displays[rng.below(displays.len())];
            let w = rng.below(60);
            let apply = |ui: &mut Ui| {
                let node = ui.find(&c).unwrap();
                match op {
                    0 => ui.set_style(node, &format!("display: {d}")).unwrap(),
                    1 => {
                        let s = ui.add(None, "span", "").unwrap();
                        ui.set(s, "text", "w").unwrap();
                        ui.set_style(s, &format!("width: {w}px")).unwrap();
                        let n = ui.context().node(node).unwrap().children.len();
                        ui.insert_child(node, n.min(1), s).unwrap();
                    }
                    2 => {
                        let kids = ui.context().node(node).unwrap().children.clone();
                        if let Some(&last) = kids.last() {
                            ui.destroy(last).unwrap();
                        }
                    }
                    _ => ui.set_style(node, &format!("display: {d}; width: {}px", 100 + w)).unwrap(),
                }
            };
            apply(&mut inc);
            apply(&mut full);
            inc.update(300.0, 300.0);
            full.frame.invalidate();
            full.update(300.0, 300.0);
            for n in inc.context().tree().iter().map(|n| n.id).collect::<Vec<_>>() {
                let (a, b) = (inc.layout(n), full.layout(n));
                assert_eq!(a.is_some(), b.is_some(), "seed {seed} step {k}: {n:?} has a layout");
                if let (Some(a), Some(b)) = (a, b) {
                    assert_eq!(a.rect, b.rect, "seed {seed} step {k}: rect of {n:?} ({})", type_name(&inc, n));
                    assert_eq!(a.is_span, b.is_span, "seed {seed} step {k}: {n:?} is a span");
                }
            }
            assert!(inc.display_list().flatten() == full.display_list().flatten(), "seed {seed} step {k}: display lists differ");
        }
    }
}

/// The trees of an updated UI and of a full build are the same: the
/// first line that differs.
fn same_tree(ui: &Ui, full: &Ui, what: &str) {
    // (a text set to nothing is a property; a full build has none)
    let (a, b) = (strip_ids(&ui.dump_tree()).replace(" text=\"\"", ""), strip_ids(&full.dump_tree()).replace(" text=\"\"", ""));
    if let Some((x, y)) = a.lines().zip(b.lines()).find(|(x, y)| x != y) {
        panic!("{what}: the update has\n{x}\na full build\n{y}");
    }
    assert_eq!(a, b, "{what}");
}

/// A full build of `src` with `from` written as `to`, to compare an
/// updated UI with.
fn full_of(src: &str, w: f32, h: f32, from: &str, to: &str) -> Ui {
    load(&src.replacen(from, to, 1), w, h)
}

const PLAY: &str = r#"<link rel="preset" href="html">
<body style="margin: 0; padding: 10px; font: 700 12px sans-serif">
  <style>
    .act { display: inline-flex; align-items: center; justify-content: center; min-height: 44px; min-width: 96px; padding: 0 12px }
    .foot { display: flex; width: 200px }
    .foot > .act { flex: 1 }
  </style>
  <span class="foot"><span id="act" class="act">Play</span></span>
  <span class="foot"><span id="end" class="act" style="justify-content: flex-end; align-items: flex-end">Play</span></span>
  <span class="foot"><span id="col" class="act" style="flex-direction: column; align-items: flex-start">Play</span></span>
</body>"#;

/// The words of an inline-flex span are its anonymous item:
/// justify-content and align-items place them. Chromium: "Play" in the
/// middle of the 200 x 44 box.
#[test]
fn an_inline_flex_span_places_its_own_words() {
    let mut ui = load(PLAY, 240.0, 200.0);
    // (the middle, or the right bottom, of the words; and of the content box)
    let words = |ui: &Ui, id: &str| {
        let l = ui.layout(ui.find(id).unwrap()).unwrap();
        let t = l.text.as_ref().unwrap();
        let line = &t.lines[0];
        (l.content.x + line.x, l.content.y + line.top, line.width, line.height, l.rect)
    };
    let (x, y, w, h, r) = words(&ui, "act");
    assert_eq!((r.x, r.y, r.width, r.height), (10.0, 10.0, 200.0, 44.0));
    assert!((x + w / 2.0 - 110.0).abs() < 0.01 && (y + h / 2.0 - 32.0).abs() < 0.01, "{x} {y} {w} {h}");
    let (x, y, w, h, r) = words(&ui, "end");
    assert!((x + w - (r.x + r.width - 12.0)).abs() < 0.01 && (y + h - (r.y + r.height)).abs() < 0.01, "{x} {y} {w} {h} {r:?}");
    // a column: justify-content is down the box, align-items across it
    let (x, y, _, h, r) = words(&ui, "col");
    assert!((x - (r.x + 12.0)).abs() < 0.01 && (y + h / 2.0 - (r.y + r.height / 2.0)).abs() < 0.01, "{x} {y} {r:?}");
    // a new word: still in the middle; an update equals a full build
    let act = ui.find("act").unwrap();
    ui.set(act, "text", "Play now").unwrap();
    ui.update(240.0, 200.0);
    let (x, _, w, _, _) = words(&ui, "act");
    assert!((x + w / 2.0 - 110.0).abs() < 0.01);
    let full = full_of(PLAY, 240.0, 200.0, ">Play<", ">Play now<");
    let fw = words(&full, "act");
    assert_eq!((x, w), (fw.0, fw.2));
    same_tree(&ui, &full, "a new word");
}

const CHIPS: &str = r#"<link rel="preset" href="html">
<body style="margin: 0; padding: 10px; font: 700 11px sans-serif">
  <style>
    *, *::before, *::after { box-sizing: border-box }
    .col { display: flex; flex-direction: column; align-items: center; width: 300px; gap: 8px; padding: 8px 0 }
    .chip { display: inline-flex; align-items: center; gap: 4px; height: 24px; padding: 0 8px; border: 1px solid #888; white-space: nowrap }
    .live::before { content: ""; width: 6px; height: 6px; border-radius: 999px; background: currentColor }
    .end::after { content: ""; width: 6px; height: 6px; background: currentColor }
  </style>
  <div class="col">
    <span id="a" class="chip">128K PLAYING</span>
    <span id="b" class="chip live">128K PLAYING</span>
    <div id="c" class="chip live">128K PLAYING</div>
    <span id="d" class="chip live end">128K PLAYING</span>
  </div>
</body>"#;

/// `::before` and `::after` make a node on a span too. In an inline-flex
/// span its box and the span's words are items: the gap goes between
/// them and align-items centers the dot. Chromium: the chip with the dot
/// is 10 px wider (105.3 against 95.3), as wide as the div chip.
#[test]
fn a_span_gets_its_before_and_after_nodes() {
    let mut ui = load(CHIPS, 320.0, 160.0);
    let (a, b, c, d) = (rect(&ui, "a"), rect(&ui, "b"), rect(&ui, "c"), rect(&ui, "d"));
    assert!((b.2 - a.2 - 10.0).abs() < 0.01, "{a:?} {b:?}");
    assert_eq!(b.2, c.2, "the span and the div chip: {b:?} {c:?}");
    assert!((d.2 - a.2 - 20.0).abs() < 0.01, "before and after: {a:?} {d:?}");
    let dot = |ui: &Ui, host: &str| {
        let kids = &ui.context().node(ui.find(host).unwrap()).unwrap().children;
        let g = kids.iter().copied().find(|&k| type_name(ui, k) == "pseudo-before").expect("a ::before node");
        let r = ui.layout(g).unwrap().rect;
        (r.x, r.y, r.width, r.height)
    };
    for host in ["b", "c", "d"] {
        let (r, g) = (rect(&ui, host), dot(&ui, host));
        assert_eq!((g.2, g.3), (6.0, 6.0), "{host}");
        // (a box in a text sits on whole pixels: within half a pixel)
        assert!((g.0 - (r.0 + 9.0)).abs() <= 0.5, "after the border and the padding: {host} {r:?} {g:?}");
        let l = ui.layout(ui.find(host).unwrap()).unwrap();
        assert!((g.1 + 3.0 - (r.1 + 12.0)).abs() <= 0.5, "in the middle: {host} {r:?} {g:?} {:?}", l.content);
    }
    // the words start after the dot and the gap
    let words = |ui: &Ui, host: &str| {
        let l = ui.layout(ui.find(host).unwrap()).unwrap();
        let t = l.text.as_ref().unwrap();
        let first = t.glyphs.first().unwrap();
        l.content.x + first.x
    };
    assert!((words(&ui, "b") - (b.0 + 9.0 + 10.0)).abs() < 1.0, "{} {b:?}", words(&ui, "b"));
    // the class goes and comes back: an update equals a full build
    let b_node = ui.find("b").unwrap();
    for on in [false, true, false] {
        if on {
            ui.add_class(b_node, "live").unwrap();
        } else {
            ui.remove_class(b_node, "live").unwrap();
        }
        ui.update(320.0, 160.0);
        let full = full_of(CHIPS, 320.0, 160.0, r#"id="b" class="chip live""#, if on { r#"id="b" class="chip live""# } else { r#"id="b" class="chip""# });
        same_tree(&ui, &full, &format!("live = {on}"));
        assert_eq!(rect(&ui, "b").2, if on { b.2 } else { a.2 });
    }
}

const WHEN: &str = r#"<link rel="preset" href="html">
<body style="margin: 0; padding: 10px; font: 700 12px sans-serif">
  <style>
    .when { display: flex; flex-wrap: wrap; justify-content: space-between; gap: 8px; row-gap: 4px; width: 200px; white-space: nowrap }
    .when > span:first-child { min-width: 0; white-space: normal }
    .when > span:last-child { flex: none; margin-left: auto }
    .when > span:empty { display: none }
    .when > span:empty + span { margin-left: 0 }
    .clock { display: inline-flex; align-items: center; gap: 4px }
    .clock svg { width: 12px; height: 12px }
  </style>
  <span class="when"><span id="w1">On now</span><span id="w2"><span class="clock"><svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="10"/></svg>2h 0m</span></span></span>
</body>"#;

/// A span with words of its own is not `:empty` (its text is a property,
/// not a child node). Chromium: "On now" at the left (56.9 px), the clock
/// at the right. When the text goes, the span is empty.
#[test]
fn a_span_with_words_is_not_empty() {
    let mut ui = load(WHEN, 240.0, 100.0);
    let (w1, w2) = (rect(&ui, "w1"), rect(&ui, "w2"));
    assert!(w1.0 == 10.0 && w1.2 > 40.0 && w1.3 > 10.0, "{w1:?}");
    assert_eq!(w2.0 + w2.2, 210.0, "{w2:?}");
    let w1_node = ui.find("w1").unwrap();
    for text in ["", "On now", ""] {
        ui.set(w1_node, "text", text).unwrap();
        ui.update(240.0, 100.0);
        let full = full_of(WHEN, 240.0, 100.0, ">On now<", &format!(">{text}<"));
        same_tree(&ui, &full, &format!("text = {text:?}"));
        assert_eq!(rect(&ui, "w2").0, if text.is_empty() { 10.0 } else { w2.0 }, "{text:?} {}", ui.dump_tree());
    }
}

/// The anonymous texts of flex containers have no box (`display:
/// contents`): their styles are changed copies of a shared style. They
/// share one copy again, not one per node.
#[test]
fn blockified_texts_share_one_style() {
    let items: String = (0..50).map(|i| format!("<div class=\"item\">label {i} <b>bold</b></div>")).collect();
    let page = format!(
        r#"<!DOCTYPE html>
<link rel="preset" href="html">
<html><body><style>.item {{ display: flex; gap: 4px }}</style>{items}</body></html>"#
    );
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(&page).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(600.0, 900.0);
    let ctx = ui.context();
    let anonymous = ctx.registry().find(ctx.lookup_atom(crate::html::ANONYMOUS).unwrap()).unwrap();
    let styles: Vec<*const rf_core::style::ComputedStyle> = ctx.tree().iter().filter(|n| n.ty == anonymous).filter_map(|n| ui.layout(n.id)).map(|l| std::sync::Arc::as_ptr(&l.style)).collect();
    assert_eq!(styles.len(), 50, "one anonymous text per item");
    let mut unique = styles.clone();
    unique.sort_unstable();
    unique.dedup();
    assert!(unique.len() <= 2, "{} copies of the style for 50 texts", unique.len());
}

/// Text, a `<br>` and text in a grid or flex box are one anonymous item
/// of two lines, as browsers make a `<br>` a piece of text (gap 131):
/// in a span that is a grid item the `<br>` breaks the line too. When a
/// `<br>` or a box comes or goes in a `<show>`, or the text changes, an
/// update equals a full build.
#[test]
fn text_and_br_in_a_grid_are_one_item() {
    const PAGE: &str = r#"<link rel="preset" href="html"><body style="margin: 0">
      <style>.g { display: grid; place-items: center; width: 160px; height: 120px; font: 16px sans-serif } .f { display: flex }</style>
      <b id="a" class="g">{w1}<show when={br}><br></show>in</b>
      <b id="b" class="g"><span id="bs">Locked<show when={br}><br></show>{w2}</span></b>
      <div id="c" class="g f">Locked<br>in<show when={boxed}><i id="ib" style="display: block">box</i></show></div>
      <p id="d" class="g">{w1}<br>{w2}</p>
    </body>"#;
    let build = |br: bool, boxed: bool, w1: &str, w2: &str| {
        let mut ui = Ui::with_threads(1);
        ui.set_data("br", br);
        ui.set_data("boxed", boxed);
        ui.set_data("w1", w1);
        ui.set_data("w2", w2);
        let root = ui.load_markup(PAGE).unwrap_or_else(|e| panic!("{e:#?}"));
        ui.set_root(root).unwrap();
        ui.update(400.0, 600.0);
        ui
    };
    // the lines of the texts in a box (an anonymous text no selector finds)
    let lines = |ui: &Ui, id: &str| -> Vec<f32> {
        let n = ui.find(id).unwrap();
        let mut texts = vec![n];
        texts.extend(ui.context().node(n).unwrap().children.iter().copied());
        texts.iter().filter_map(|&t| ui.layout(t)?.text.as_ref().map(|tl| tl.lines.iter().map(|l| l.width).collect::<Vec<_>>())).flatten().collect()
    };
    let mut ui = build(true, false, "Locked", "in");
    for id in ["a", "bs", "c", "d"] {
        assert_eq!(lines(&ui, id).len(), 2, "#{id}: one item of two lines\n{}", ui.dump_tree());
    }
    // the item is in the middle of the box: its two lines too
    let bs = rect(&ui, "bs");
    assert!((bs.0 + bs.2 / 2.0 - 80.0).abs() < 0.01 && (bs.1 + bs.3 / 2.0 - 180.0).abs() < 0.5, "{bs:?}");
    let steps: [(bool, bool, &str, &str); 6] = [(false, false, "Locked", "in"), (true, false, "Locked", "in"), (true, true, "Locked", "in"), (true, true, "Gone", "out"), (false, true, "Gone", "out"), (true, false, "Locked", "in")];
    for (k, &(br, boxed, w1, w2)) in steps.iter().enumerate() {
        ui.set_data("br", br);
        ui.set_data("boxed", boxed);
        ui.set_data("w1", w1);
        ui.set_data("w2", w2);
        ui.update(400.0, 600.0);
        let full = build(br, boxed, w1, w2);
        same_tree(&ui, &full, &format!("step {k}"));
        assert_eq!(lines(&ui, "a").len(), if br { 2 } else { 1 }, "step {k}");
        assert_eq!(lines(&ui, "bs").len(), if br { 2 } else { 1 }, "step {k}");
    }
}
