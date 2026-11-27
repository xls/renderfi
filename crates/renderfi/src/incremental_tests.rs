//! The incremental update against a full one. Two UIs get the same random
//! changes. One updates the normal way (only what changed); the other
//! starts over before every update. Their styles, boxes, text and display
//! lists must be the same.

use crate::native::{Children, Event, Handled, NativeWidget, Painter, Size, WidgetCx};
use crate::*;
use rf_util::Rng;

const CSS: &str = "
    box { padding: 2 }
    text { font-size: 13 }
    .row { flex-direction: row; gap: 3 }
    .col { flex-direction: column; gap: 2 }
    .grid { display: grid; grid-template-columns: 1fr 2fr 60px; gap: 4 }
    .block { display: block; margin: 4 }
    .fixed { width: 90; height: 40; overflow: hidden }
    .grow { flex-grow: 1 }
    .wide { width: 60% }
    .abs { position: absolute; left: 12; top: 7 }
    .hide { display: none }
    .big text { font-size: 18 }
    .big > .row { padding: 6 }
    .theme { --pad: 9; --ink: #40c0ff }
    .var { padding: var(--pad, 1); color: var(--ink, #ffffff) }
    .row:hover { background-color: #303a50 }
    .col:hover > text { color: #ffcc00 }
    box:first-child { margin: 1 }
    [kind=note] { border-width: 2 }
    span.em { font-weight: bold }
    @media (min-width: 500px) { .wide { width: 40% } .col { gap: 6 } }
";

const CLASSES: &[&str] = &["row", "col", "grid", "block", "fixed", "grow", "wide", "abs", "hide", "big", "theme", "var", "em"];
// with emoji (a colour glyph, a family joined into one cluster, a flag) and a combining mark
const WORDS: &[&str] = &["", "a", "render", "two words", "a longer line of text that wraps in a narrow box", "x y z", "fi ffl 0123", "ok \u{1F600} done", "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467} family \u{1F1E9}\u{1F1EA}", "e\u{301}te\u{301} cafe\u{301}"];
const PROPS: &[(&str, &[&str])] = &[
    ("width", &["auto", "30", "120", "50%"]),
    ("height", &["auto", "20", "75"]),
    ("min-width", &["auto", "40"]),
    ("max-height", &["auto", "50"]),
    ("margin", &["0", "3", "5 1 0 8"]),
    ("padding", &["0", "4"]),
    ("flex-grow", &["0", "1"]),
    ("flex-shrink", &["1", "0"]),
    ("left", &["auto", "5", "40"]),
    ("top", &["auto", "9"]),
    ("position", &["relative", "absolute"]),
    ("display", &["flex", "block", "none", "grid"]),
    ("overflow", &["visible", "hidden", "scroll"]),
    ("color", &["#ff0000", "#00ff00", "#8080ff"]),
    ("background-color", &["#202020", "#404060"]),
    ("font-size", &["11", "16"]),
    ("font-family", &["sans", "mono", "\"Noto Serif\", serif", "monospace", "no-such-font, sans-serif"]),
    ("font-style", &["normal", "italic", "oblique"]),
    ("font-weight", &["normal", "bold"]),
    ("letter-spacing", &["0", "1.5", "-0.5"]),
    ("white-space", &["normal", "nowrap"]),
    ("text-align", &["start", "center", "end"]),
    ("opacity", &["1", "0.5"]),
    ("vertical-align", &["baseline", "middle", "top"]),
    ("kind", &["", "note"]),
    ("len", &["1", "4", "9"]),
    ("inert", &["true", "false"]),
    ("modal", &["true", "false"]),
    ("password", &["true", "false"]),
];

/// A native widget with a size of its own: `len` characters wide, wrapped
/// to the room it gets.
struct Meter;

impl NativeWidget for Meter {
    fn measure(&mut self, cx: &mut WidgetCx, available: Size) -> Option<Size> {
        let wanted = cx.prop_f32("len") * 11.0;
        let width = wanted.min(available.width.max(11.0));
        Some(Size::new(width, (wanted / width).ceil() * 10.0))
    }
    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        let s = cx.size();
        p.rect(native::Rect::new(0.0, 0.0, s.width, s.height), cx.text_style().color);
    }
}

/// A native widget that places its children: one under the other, each as
/// high as it wants. It shows the first six only (the others are hidden).
struct Pile;

impl Pile {
    /// The height of the pile at `width`; `place` gets each child's box.
    fn flow(cx: &WidgetCx, width: f32, mut place: impl FnMut(usize, native::Rect)) -> f32 {
        let mut y = 0.0;
        for (i, &child) in cx.children().iter().take(6).enumerate() {
            let h = cx.measure_child(child, Size::new(width, f32::INFINITY)).height;
            place(i, native::Rect::new(1.0, y, width - 2.0, h));
            y += h + 2.0;
        }
        y
    }
}

impl NativeWidget for Pile {
    fn places_children(&self) -> bool {
        true
    }
    fn measure(&mut self, cx: &mut WidgetCx, available: Size) -> Option<Size> {
        let width = if available.width.is_finite() { available.width.max(20.0) } else { 150.0 };
        Some(Size::new(width, Pile::flow(cx, width, |_, _| {})))
    }
    fn layout(&mut self, cx: &mut WidgetCx, size: Size, children: &mut Children) {
        Pile::flow(cx, size.width, |i, r| children.place(i, r));
    }
    fn paint(&mut self, _cx: &mut WidgetCx, _p: &mut Painter) {}
}

fn new_ui() -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    let len = PropDesc { flags: rf_core::flags::LAYOUT | rf_core::flags::PAINT, ..native::prop("len", Kind::Float, 3.0) };
    ui.register_native("meter", "box", vec![len], &[], |_| Box::new(Meter)).unwrap();
    ui.register_native("pile", "box", Vec::new(), &[], |_| Box::new(Pile)).unwrap();
    ui.context_mut().add_type("tagged", "box", "", &[], vec![native::prop("kind", Kind::String, "")]).unwrap();
    ui.set_stylesheet("main", CSS).unwrap();
    let root = ui.add(None, "box", "flex-direction: column").unwrap();
    ui.set_root(root).unwrap();
    ui
}

/// Nodes under the root, parents first.
fn live(ui: &Ui) -> Vec<NodeId> {
    let mut out = vec![ui.context().root().unwrap()];
    let mut i = 0;
    while i < out.len() {
        out.extend(ui.context().node(out[i]).unwrap().children.iter().copied());
        i += 1;
    }
    out
}

fn type_name(ui: &Ui, node: NodeId) -> String {
    let n = ui.context().node(node).unwrap();
    ui.context().atom_name(ui.context().registry().get(n.ty).unwrap().name).unwrap().to_string()
}

/// One random change, made the same way in every UI given.
fn change(r: &mut Rng, uis: &mut [&mut Ui], size: &mut (f32, f32)) {
    let nodes = live(uis[0]);
    let n = *r.pick(&nodes);
    let ty = type_name(uis[0], n);
    let to = *r.pick(&nodes);
    let can_move = n != nodes[0] && !uis[0].context().tree().is_ancestor(n, to);
    let mut all = |f: &dyn Fn(&mut Ui)| uis.iter_mut().for_each(|ui| f(ui));
    match r.below(16) {
        // a new node: what can go where follows the types
        0..=3 => {
            let kinds: &[&str] = match ty.as_str() {
                "text" => &["span", "span", "i", "b", "box", "meter", "text"],
                "span" | "i" | "b" | "input" | "textarea" => &["box"],
                _ => &["box", "box", "tagged", "text", "text", "input", "textarea", "meter", "pile"],
            };
            let (kind, class, word) = (*r.pick(kinds), *r.pick(CLASSES), *r.pick(WORDS));
            let at = r.below(8);
            all(&|ui| {
                let c = ui.context_mut().create(kind).unwrap();
                ui.set(c, "class", class).unwrap();
                if matches!(kind, "text" | "span" | "i" | "b" | "input" | "textarea") {
                    ui.set(c, "text", word).unwrap();
                }
                ui.insert_child(n, at, c).unwrap();
            });
        }
        4 | 5 => {
            let class = *r.pick(CLASSES);
            all(&|ui| drop(ui.toggle_class(n, class)));
        }
        6..=8 => {
            let (name, values) = *r.pick(PROPS);
            let value = *r.pick(values);
            // a property the type does not have is an error in every UI alike
            all(&|ui| drop(ui.set_style(n, &format!("{name}: {value}"))));
        }
        9 | 10 => {
            let word = *r.pick(WORDS);
            all(&|ui| drop(ui.set(n, "text", word)));
        }
        11 => {
            if n != nodes[0] {
                all(&|ui| ui.destroy(n).unwrap());
            }
        }
        12 => {
            let at = r.below(8);
            if can_move {
                all(&|ui| ui.insert_child(to, at, n).unwrap());
            }
        }
        13 => *size = (*r.pick(&[300.0, 480.0, 520.0, 800.0]), *r.pick(&[200.0, 600.0])),
        // the pointer: hover styles
        14 => {
            let (x, y) = (r.below(size.0 as usize) as f32, r.below(size.1 as usize) as f32);
            all(&|ui| drop(ui.input(Input::PointerMove { x, y })));
        }
        _ => all(&|ui| drop(ui.input(Input::PointerLeave))),
    }
}

/// What a text layout shows, without the colors (those are read from the
/// styles when painting).
fn text_shape(t: &rf_text::TextLayout) -> impl PartialEq + std::fmt::Debug + use<> {
    let glyphs: Vec<_> = t.glyphs.iter().map(|g| (g.font, g.glyph, g.x.to_bits(), g.y.to_bits(), g.size.to_bits(), g.cluster)).collect();
    (glyphs, t.lines.clone(), t.inlines.clone(), t.width.to_bits(), t.height.to_bits())
}

#[track_caller]
fn assert_same(a: &mut Ui, b: &mut Ui, what: &str) {
    for n in a.context().tree().iter().map(|n| n.id).collect::<Vec<_>>() {
        let (la, lb) = (a.layout(n), b.layout(n));
        // the node's type and the types above it, for the message
        let path: Vec<String> = std::iter::successors(Some(n), |&n| a.context().node(n)?.parent).map(|n| type_name(a, n)).collect();
        let name = format!("{what}: {} {n:?}", path.join(" in "));
        let (Some(la), Some(lb)) = (la, lb) else {
            assert_eq!(la.is_some(), lb.is_some(), "{name}: has a layout");
            continue;
        };
        assert_eq!(la.style, lb.style, "{name}: style");
        assert_eq!(la.rect, lb.rect, "{name}: rect");
        assert_eq!(la.content, lb.content, "{name}: content box");
        assert_eq!(la.content_size, lb.content_size, "{name}: content size");
        assert_eq!((la.cursor, la.ignores_pointer, la.placeholder, la.is_span), (lb.cursor, lb.ignores_pointer, lb.placeholder, lb.is_span), "{name}: flags");
        assert_eq!((la.inert, la.modal), (lb.inert, lb.modal), "{name}: inert, modal");
        assert_eq!(la.spans(), lb.spans(), "{name}: spans");
        assert_eq!(la.text.as_deref().map(text_shape), lb.text.as_deref().map(text_shape), "{name}: text");
        assert_eq!(la.field.as_ref().map(|f| (f.width, f.height)), lb.field.as_ref().map(|f| (f.width, f.height)), "{name}: field");
    }
    assert_eq!(a.dump_tree(), b.dump_tree(), "{what}: dump");
    assert_eq!(a.frame.modals, b.frame.modals, "{what}: focus scopes");
    assert!(a.display_list() == b.display_list(), "{what}: display lists differ");
}

#[test]
fn random_changes_match_a_full_update() {
    let mut r = Rng::new(0x9E37_79B9_7F4A_7C15);
    let mut relayouts = 0;
    for case in 0..150 {
        let (mut inc, mut full) = (new_ui(), new_ui());
        let mut size = (480.0, 600.0);
        for round in 0..80 {
            for _ in 0..1 + r.below(if round < 10 { 6 } else { 3 }) {
                change(&mut r, &mut [&mut inc, &mut full], &mut size);
            }
            relayouts += inc.update(size.0, size.1).relayout as u32;
            full.frame.invalidate();
            full.update(size.0, size.1);
            assert_same(&mut inc, &mut full, &format!("case {case}, round {round}"));
        }
    }
    assert!(relayouts > 5000, "the changes must lay out often ({relayouts})");
}

// ---- selectors: classes, ids, attributes and states on deep trees ------------------

/// Classes, ids and kinds the selector rules and the changes use.
const SEL_CLASSES: &[&str] = &["k0", "k1", "k2", "k3", "k4", "k5", "k6", "k7"];
const SEL_IDS: &[&str] = &["i0", "i1", "i2", "i3"];
const SEL_KINDS: &[&str] = &["", "a", "b"];

/// Many rules of every kind the invalidation follows: subjects, ancestors
/// left of descendant and child combinators (two and three levels),
/// attributes, ids, states, `:first-child` and `:last-child`, inherited
/// values and variables.
fn selector_sheet(r: &mut Rng) -> String {
    let mut css = String::from("box { padding: 1 } text { font-size: 12 } ");
    let c = |r: &mut Rng| format!(".{}", r.pick(SEL_CLASSES));
    let compound = |r: &mut Rng| match r.below(9) {
        0 => format!("#{}", r.pick(SEL_IDS)),
        1 => format!("[kind={}]", r.pick(&["a", "b"])),
        2 => "[kind]".to_string(),
        3 => format!("{}:hover", c(r)),
        4 => format!("{}:focus", c(r)),
        5 => format!("{}{}", r.pick(&["box", "text", "tagged"]), c(r)),
        6 => format!("{}{}", c(r), r.pick(&[":checked", ":disabled", ":first-child", ":last-child"])),
        _ => c(r),
    };
    let decls = [
        "color: #ff4040",
        "color: #40ff40",
        "background-color: #303050",
        "padding: 3",
        "margin: 2",
        "font-size: 15",
        "width: 40",
        "flex-direction: column",
        "--pad: 5",
        "padding: var(--pad, 2)",
        "border-width: 1",
        "display: none",
        "font-weight: bold",
    ];
    for _ in 0..160 {
        let sel = match r.below(6) {
            0 | 1 => compound(r),
            2 => format!("{} {}", compound(r), compound(r)),
            3 => format!("{} > {}", compound(r), compound(r)),
            4 => format!("{} {} > {}", compound(r), compound(r), compound(r)),
            _ => format!("{} > {} {}", compound(r), compound(r), compound(r)),
        };
        css.push_str(&format!("{sel} {{ {} }}\n", r.pick(&decls)));
    }
    css
}

fn selector_ui(css: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    ui.context_mut().add_type("tagged", "box", "", &[], vec![native::prop("kind", Kind::String, "")]).unwrap();
    ui.set_stylesheet("main", css).unwrap();
    let root = ui.add(None, "box", "flex-direction: column").unwrap();
    ui.set_root(root).unwrap();
    ui
}

/// One random change that selectors can see, made the same way in every UI.
fn selector_change(r: &mut Rng, uis: &mut [&mut Ui], size: (f32, f32)) {
    let nodes = live(uis[0]);
    let n = *r.pick(&nodes);
    let to = *r.pick(&nodes);
    let can_move = n != nodes[0] && !uis[0].context().tree().is_ancestor(n, to);
    let is_text = type_name(uis[0], n) == "text";
    let mut all = |f: &dyn Fn(&mut Ui)| uis.iter_mut().for_each(|ui| f(ui));
    match r.below(20) {
        // a small subtree, mostly under a node deep down
        0..=3 if !is_text => {
            let shape: Vec<(usize, &str, &str)> = (0..1 + r.below(4)).map(|_| (r.below(8), *r.pick(&["box", "tagged", "text"]), *r.pick(SEL_CLASSES))).collect();
            let kind = *r.pick(SEL_KINDS);
            all(&|ui| {
                let mut made: Vec<NodeId> = vec![n];
                for &(at, ty, class) in &shape {
                    let c = ui.context_mut().create(ty).unwrap();
                    ui.set(c, "class", class).unwrap();
                    if ty == "text" {
                        ui.set(c, "text", "label").unwrap();
                    } else if ty == "tagged" {
                        ui.set(c, "kind", kind).unwrap();
                    }
                    // under the last box made, or under `n`
                    let parent = *made.iter().rev().find(|&&p| type_name(ui, p) != "text").unwrap();
                    ui.insert_child(parent, at, c).unwrap();
                    made.push(c);
                }
            });
        }
        4..=6 => {
            let class = *r.pick(SEL_CLASSES);
            all(&|ui| drop(ui.toggle_class(n, class)));
        }
        7 => {
            let classes = format!("{} {}", r.pick(SEL_CLASSES), r.pick(SEL_CLASSES));
            all(&|ui| drop(ui.set(n, "class", classes.as_str())));
        }
        8 => {
            let id = if r.one_in(3) { "" } else { *r.pick(SEL_IDS) };
            all(&|ui| drop(ui.set(n, "id", id)));
        }
        9 => {
            let kind = *r.pick(SEL_KINDS);
            all(&|ui| drop(ui.set(n, "kind", kind)));
        }
        10 => {
            let (prop, on) = (*r.pick(&["checked", "disabled"]), r.one_in(2));
            all(&|ui| drop(ui.set(n, prop, on)));
        }
        11 | 12 => {
            let (x, y) = (r.below(size.0 as usize) as f32, r.below(size.1 as usize) as f32);
            all(&|ui| drop(ui.input(Input::PointerMove { x, y })));
        }
        13 => all(&|ui| ui.focus(Some(n))),
        14 => all(&|ui| ui.focus(None)),
        15 if n != nodes[0] => all(&|ui| ui.destroy(n).unwrap()),
        16 | 17 if can_move => {
            let at = r.below(8);
            all(&|ui| ui.insert_child(to, at, n).unwrap());
        }
        18 => {
            let color = *r.pick(&["#102030", "#ffffff"]);
            all(&|ui| drop(ui.set_style(n, &format!("color: {color}"))));
        }
        _ => all(&|ui| drop(ui.input(Input::PointerLeave))),
    }
}

/// Restyling only what the selectors can see a change from gives the
/// same styles, boxes and pictures as restyling everything.
#[test]
fn selector_changes_match_a_full_restyle() {
    let mut r = Rng::new(0x51EC_7012_A11C_E5ED);
    let (mut matched, mut styled) = (0, 0);
    for case in 0..60 {
        let css = selector_sheet(&mut r);
        let (mut inc, mut full) = (selector_ui(&css), selector_ui(&css));
        let size = (420.0, 900.0);
        for round in 0..60 {
            for _ in 0..1 + r.below(if round < 15 { 8 } else { 3 }) {
                selector_change(&mut r, &mut [&mut inc, &mut full], size);
            }
            let st = inc.update(size.0, size.1);
            (matched, styled) = (matched + st.matched, styled + st.styled);
            full.frame.invalidate();
            full.update(size.0, size.1);
            assert_same(&mut inc, &mut full, &format!("case {case}, round {round}"));
        }
    }
    // (the incremental updates did match selectors, but not everywhere)
    assert!(matched > 2000 && matched < styled, "matched {matched}, styled {styled}");
}

/// A change in one row of a big list costs that row, not the list.
#[test]
fn work_follows_the_change() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("main", ".row { flex-direction: row; height: 20; flex-shrink: 0; overflow: hidden } .cell { width: 50 }").unwrap();
    let root = ui.add(None, "box", "flex-direction: column").unwrap();
    ui.set_root(root).unwrap();
    let mut cells = Vec::new();
    for _ in 0..200 {
        let row = ui.add(Some(root), "box", "").unwrap();
        ui.set(row, "class", "row").unwrap();
        for i in 0..10 {
            let cell = ui.add_text(row, &format!("cell {i}"), "").unwrap();
            ui.set(cell, "class", "cell").unwrap();
            cells.push(cell);
        }
    }
    let first = ui.update(800.0, 600.0);
    assert_eq!((first.nodes, first.styled), (2201, 2201));

    // a text: one node styled, its row laid out
    ui.set(cells[777], "text", "changed").unwrap();
    let st = ui.update(800.0, 600.0);
    assert!(st.relayout);
    assert_eq!(st.styled, 1);
    assert_eq!(ui.frame.last_changed, 0, "a fixed cell in a fixed row: no box changes");

    // a row grows: the rows after it move, nothing in them is laid out
    let row = ui.context().node(cells[777]).unwrap().parent.unwrap();
    ui.set_style(row, "height: 30").unwrap();
    let st = ui.update(800.0, 600.0);
    assert_eq!(st.styled, 1);
    // new boxes: the row, its 10 cells, the 122 rows after it, and the root's content
    assert_eq!(ui.frame.last_changed, 134);
    assert_eq!(ui.layout(*cells.last().unwrap()).unwrap().rect.y, 199.0 * 20.0 + 10.0);

    // a color: no layout at all
    ui.set_style(cells[3], "color: #ff0000").unwrap();
    let st = ui.update(800.0, 600.0);
    assert!(!st.relayout);
    assert_eq!(st.styled, 1);
}

/// A native widget that grows by 10 pixels with every press.
struct Grower(f32);

impl NativeWidget for Grower {
    fn measure(&mut self, _cx: &mut WidgetCx, _available: Size) -> Option<Size> {
        Some(Size::new(50.0, self.0))
    }
    fn paint(&mut self, _cx: &mut WidgetCx, _p: &mut Painter) {}
    fn event(&mut self, cx: &mut WidgetCx, e: &Event) -> Handled {
        if let Event::PointerDown { .. } = e {
            self.0 += 10.0;
            cx.request_layout();
        }
        Handled::Yes
    }
}

/// `request_layout` of a native widget lays out that widget (and what its
/// size moves), without styling anything and without a full layout.
#[test]
fn a_native_widget_asks_for_its_own_layout() {
    let build = || {
        let mut ui = Ui::with_threads(1);
        ui.register_native("grower", "box", Vec::new(), &[], |_| Box::new(Grower(20.0))).unwrap();
        let root = ui.add(None, "box", "flex-direction: column; align-items: flex-start").unwrap();
        ui.set_root(root).unwrap();
        // a panel of fixed size around the widget: a relayout boundary
        let panel = ui.add(Some(root), "box", "width: 200; height: 100; overflow: hidden; flex-direction: column; align-items: flex-start").unwrap();
        let grower = ui.add(Some(panel), "grower", "").unwrap();
        let below = ui.add(Some(panel), "box", "width: 10; height: 10").unwrap();
        for _ in 0..50 {
            ui.add_text(root, "a line", "").unwrap();
        }
        ui.update(400.0, 2000.0);
        (ui, grower, below)
    };
    let (mut ui, grower, below) = build();
    let (mut full, ..) = build();
    assert_eq!(ui.layout(grower).unwrap().rect.height, 20.0);
    for press in 1..=3 {
        for ui in [&mut ui, &mut full] {
            ui.input(Input::PointerDown { x: 5.0, y: 5.0, button: PointerButton::Primary, mods: Modifiers::default() });
            ui.input(Input::PointerUp { x: 5.0, y: 5.0, button: PointerButton::Primary });
        }
        let st = ui.update(400.0, 2000.0);
        assert!(st.relayout);
        assert_eq!(st.styled, 0, "nothing is styled again");
        // new boxes: the widget and the box under it (and the panel's content size)
        assert_eq!(ui.frame.last_changed, 3);
        assert_eq!(ui.layout(grower).unwrap().rect.height, 20.0 + 10.0 * press as f32);
        assert_eq!(ui.layout(below).unwrap().rect.y, 20.0 + 10.0 * press as f32);
        full.frame.invalidate();
        full.update(400.0, 2000.0);
        assert_same(&mut ui, &mut full, "after a press");
    }
}
