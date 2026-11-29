//! What the graph draws follows every interaction, frame by frame: the
//! nodes are drawn where they are (their screen place), the wires end at
//! the ports, and a frame drawn from the frame before (only the damage)
//! shows the same pixels as a frame drawn in full.
//!
//! After every frame of every drag, `check` compares the display list
//! with the places of the nodes and ports, and the pixels of the CPU
//! renderer that draws only the damage with a full picture.

use renderfi::links::Side;
use renderfi::{Cmd, DisplayList, FatmapRenderer, Input, Key, Modifiers, NodeId, PathVerb, PointerButton, Rect, Surface, Ui, Value};

const W: f32 = 640.0;
const H: f32 = 440.0;

const PAGE: &str = r##"
<box style="padding: 20; width: 640; height: 440">
  <node-graph id="g" style="width: 600; height: 400">
    <graph-node id="noise" x="40" y="40">
      <text class="node-title">Noise</text>
      <box class="node-row"><text class="grow">Value</text><node-port id="noise-out" name="out" side="right" kind="float"/></box>
      <box class="node-row"><text class="grow">Scale</text><text>4</text></box>
    </graph-node>
    <graph-node id="mix" x="300" y="80">
      <text class="node-title">Mix</text>
      <box class="node-row"><node-port id="mix-a" name="a" side="left" kind="float"/><text>A</text></box>
      <box class="node-row"><node-port id="mix-b" name="b" side="left" kind="float"/><text>B</text></box>
      <box class="node-row"><text class="grow">Result</text><node-port id="mix-out" name="out" side="right" kind="float"/></box>
    </graph-node>
    <graph-node id="out" x="300" y="260">
      <text class="node-title">Out</text>
      <box class="node-row"><node-port id="out-in" name="in" side="left"/><text>In</text></box>
    </graph-node>
    <graph-node id="far" x="900" y="100">
      <text class="node-title">Far</text>
      <box class="node-row"><node-port id="far-in" name="in" side="left"/><text>In</text></box>
    </graph-node>
    <graph-edge id="e1" from="noise.out" to="mix.a"><text id="e1-label">gain</text></graph-edge>
    <graph-edge id="e2" from="mix.out" to="far.in"/>
  </node-graph>
</box>"##;

/// The UI, the renderer that draws only the damage and its picture.
struct T {
    ui: Ui,
    g: NodeId,
    shown: Surface,
    full: FatmapRenderer,
    frames: usize,
    /// A wire is being pulled from a port: one more line is drawn.
    pulling: bool,
    /// The edge whose wire is being moved to another port: not drawn.
    hidden: Option<NodeId>,
}

fn setup() -> T {
    setup_with(PAGE)
}

fn setup_with(page: &str) -> T {
    let mut ui = Ui::with_threads(1);
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).unwrap();
    rf_nodegraph::install(&mut ui).unwrap();
    let root = ui.load_markup(page).unwrap_or_else(|e| panic!("{e:?}"));
    ui.set_root(root).unwrap();
    ui.update(W, H);
    let g = ui.find("g").unwrap();
    let mut t = T { ui, g, shown: Surface::new(W as u32, H as u32), full: FatmapRenderer::new(1), frames: 0, pulling: false, hidden: None };
    t.frame("start");
    t
}

fn mul(a: &[f32; 6], b: &[f32; 6]) -> [f32; 6] {
    [a[0] * b[0] + a[2] * b[1], a[1] * b[0] + a[3] * b[1], a[0] * b[2] + a[2] * b[3], a[1] * b[2] + a[3] * b[3], a[0] * b[4] + a[2] * b[5] + a[4], a[1] * b[4] + a[3] * b[5] + a[5]]
}

fn at(m: &[f32; 6], x: f32, y: f32) -> (f32, f32) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

fn near(a: (f32, f32), b: (f32, f32)) -> bool {
    (a.0 - b.0).abs() < 0.75 && (a.1 - b.1).abs() < 0.75
}

/// What a list draws, on the screen: the boxes (Rect, Border, StyledBox:
/// top left and bottom right corner) and the lines of stroked paths
/// (first and last point of each sub-path).
#[derive(Default, Debug)]
struct Drawn {
    boxes: Vec<((f32, f32), (f32, f32))>,
    lines: Vec<((f32, f32), (f32, f32))>,
}

fn drawn(list: &DisplayList) -> Drawn {
    let flat = list.flatten();
    let mut stack = vec![[1.0, 0.0, 0.0, 1.0, 0.0, 0.0f32]];
    let mut d = Drawn::default();
    for c in &flat.cmds {
        let m = *stack.last().unwrap();
        let mut boxed = |r: &Rect| d.boxes.push((at(&m, r.x, r.y), at(&m, r.x + r.width, r.y + r.height)));
        match c {
            Cmd::PushTransform { transform: t, .. } => stack.push(mul(&m, t)),
            Cmd::PushTransform3d { .. } => panic!("the graph draws in the plane"),
            Cmd::PopTransform => {
                stack.pop();
            }
            Cmd::Rect { rect, .. } | Cmd::Border { rect, .. } => boxed(rect),
            Cmd::StyledBox(b) => boxed(&b.rect),
            Cmd::Path { path, transform: t, stroke: Some(_), .. } => {
                let m = mul(&m, t);
                let mut cur: Option<((f32, f32), (f32, f32))> = None;
                for v in &path.verbs {
                    let p = match *v {
                        PathVerb::MoveTo(x, y) => {
                            d.lines.extend(cur.take());
                            cur = Some(((x, y), (x, y)));
                            continue;
                        }
                        PathVerb::LineTo(x, y) | PathVerb::QuadTo(_, _, x, y) | PathVerb::CubicTo(_, _, _, _, x, y) => (x, y),
                        PathVerb::Close => continue,
                    };
                    if let Some(c) = &mut cur {
                        c.1 = p;
                    }
                }
                d.lines.extend(cur);
                let n = d.lines.len();
                // (only the sub-paths of this path are mapped)
                let first = n - path.verbs.iter().filter(|v| matches!(v, PathVerb::MoveTo(..))).count();
                for l in &mut d.lines[first..] {
                    *l = (at(&m, l.0.0, l.0.1), at(&m, l.1.0, l.1.1));
                }
            }
            _ => {}
        }
    }
    d
}

fn word(ui: &Ui, node: NodeId, prop: &str) -> String {
    match ui.get(node, prop) {
        Ok(Value::String(s)) => s.to_string(),
        _ => String::new(),
    }
}

fn num(ui: &Ui, id: &str, prop: &str) -> f64 {
    match ui.get(ui.find(id).unwrap(), prop).unwrap() {
        Value::Float(v) => v,
        Value::Int(v) => v as f64,
        other => panic!("{prop} of {id} is {other:?}"),
    }
}

/// The node-port below `node` with this name.
fn port(ui: &Ui, node: NodeId, name: &str) -> Option<NodeId> {
    let ctx = ui.context();
    let mut stack = ctx.node(node)?.children.clone();
    while let Some(c) = stack.pop() {
        if word(ui, c, "name") == name && ctx.atom_name(ctx.registry().get(ctx.node(c)?.ty)?.name).as_deref() == Some("node-port") {
            return Some(c);
        }
        stack.extend(ctx.node(c)?.children.iter().copied());
    }
    None
}

/// The screen point where a wire ends at the port `node.port`.
fn port_end(ui: &Ui, name: &str) -> Option<(f32, f32)> {
    let (node, p) = name.split_once('.')?;
    let p = port(ui, ui.find(node)?, p)?;
    let side = Side::parse(&word(ui, p, "side")).unwrap_or(Side::Left);
    Some(side.anchor(ui.screen_rect(p)?))
}

fn type_is(ui: &Ui, node: NodeId, ty: &str) -> bool {
    let ctx = ui.context();
    ctx.node(node).and_then(|n| ctx.registry().get(n.ty)).and_then(|t| ctx.atom_name(t.name)).as_deref() == Some(ty)
}

impl T {
    /// A frame as a window makes it: update, then draw only what changed.
    /// Then check what is drawn.
    fn frame(&mut self, what: &str) {
        self.ui.update(W, H);
        let mut damage = Vec::new();
        self.ui.render_changes_into(&mut self.shown, 1.0, &mut damage);
        self.frames += 1;
        self.check(what);
    }

    fn input(&mut self, input: Input) -> Vec<renderfi::Action> {
        self.ui.input(input)
    }

    /// The checks of one frame.
    fn check(&mut self, what: &str) {
        let list = self.ui.display_list().clone();
        let d = drawn(&list);
        let content = self.ui.layout(self.g).unwrap().content;
        let view = rf_nodegraph::view(&mut self.ui, self.g).unwrap();
        let ui = &self.ui;
        let in_view = |r: Rect| r.x < content.x + content.width && r.x + r.width > content.x && r.y < content.y + content.height && r.y + r.height > content.y;
        // (far away no node is drawn as UI: the nodes keep their old places)
        let lod = view.zoom < 0.35;
        // every node in view is drawn where its screen place says
        let children = ui.context().node(self.g).unwrap().children.clone();
        for n in children.into_iter().filter(|&c| type_is(ui, c, "graph-node")) {
            let (id, r) = (word(ui, n, "id"), ui.screen_rect(n).unwrap());
            if lod || !in_view(r) {
                continue;
            }
            let (a, b) = ((r.x, r.y), (r.x + r.width, r.y + r.height));
            assert!(d.boxes.iter().any(|x| near(x.0, a) && near(x.1, b)), "{what}: node {id} at {r:?} is not drawn there (frame {})", self.frames);
        }
        // every wire ends at its two ports, and no other wire is drawn
        let ctx = ui.context();
        let edges: Vec<NodeId> = ctx.node(self.g).unwrap().children.iter().copied().filter(|&c| type_is(ui, c, "graph-edge")).collect();
        // (a node out of view is not drawn and not moved: its place is
        // old, and the wires at it are only counted)
        let shown = |name: &str| name.split_once('.').and_then(|(n, _)| ui.find(n)).and_then(|n| ui.screen_rect(n)).is_some_and(in_view);
        let (mut want, mut away) = (Vec::new(), 0);
        for e in edges {
            let (from, to) = (word(ui, e, "from"), word(ui, e, "to"));
            if lod || !shown(&from) || !shown(&to) {
                away += 1;
                continue;
            }
            if let (Some(a), Some(b)) = (port_end(ui, &from), port_end(ui, &to)) {
                want.push((e, (a, b)));
            }
        }
        for (e, (a, b)) in &want {
            if self.hidden == Some(*e) {
                continue;
            }
            assert!(d.lines.iter().any(|l| near(l.0, *a) && near(l.1, *b)), "{what}: no wire from {a:?} to {b:?}; drawn: {:?} (frame {})", d.lines, self.frames);
        }
        // (a wire that is being pulled is drawn too, and the selection box)
        let other = d.lines.iter().filter(|l| !want.iter().any(|(_, (a, b))| near(l.0, *a) && near(l.1, *b))).count();
        assert!(other <= self.pulling as usize + away, "{what}: {other} wires are drawn that no edge has: {:?} (frame {})", d.lines, self.frames);
        // the picture made from the damage is the full picture
        let (w, h) = (W as u32, H as u32);
        let mut full = Surface::new(w, h);
        let clear = self.ui.clear_color();
        let (dl, fonts) = self.ui.prepare_frame(W, H);
        self.full.render(dl, fonts, &mut full, 1.0, clear);
        let (a, b): (Vec<u32>, Vec<u32>) = (self.shown.rows().flatten().copied().collect(), full.rows().flatten().copied().collect());
        if let Some(i) = (0..a.len()).find(|&i| a[i] != b[i]) {
            let differ = (0..a.len()).filter(|&i| a[i] != b[i]).count();
            panic!("{what}: {differ} pixels of the picture drawn from the damage differ from a full picture, the first at {},{} (frame {})", i % w as usize, i / w as usize, self.frames);
        }
    }
}

const NONE: Modifiers = Modifiers { shift: false, ctrl: false, alt: false, logo: false };
const SHIFT: Modifiers = Modifiers { shift: true, ctrl: false, alt: false, logo: false };

impl T {
    fn mid(&self, id: &str) -> (f32, f32) {
        let r = self.ui.screen_rect(self.ui.find(id).unwrap_or_else(|| panic!("no node {id}"))).unwrap();
        (r.x + r.width / 2.0, r.y + r.height / 2.0)
    }

    /// The title of a node: a place to grab it.
    fn title(&self, id: &str) -> (f32, f32) {
        let r = self.ui.screen_rect(self.ui.find(id).unwrap()).unwrap();
        (r.x + 30.0, r.y + 8.0)
    }

    /// A drag in `steps` moves, with a frame after each move. Returns the
    /// graph's actions (without view changes) as text.
    fn drag(&mut self, what: &str, from: (f32, f32), to: (f32, f32), steps: usize, button: PointerButton, mods: Modifiers) -> Vec<String> {
        let mut out = self.input(Input::PointerMove { x: from.0, y: from.1 });
        out.extend(self.input(Input::PointerDown { x: from.0, y: from.1, button, mods }));
        self.frame(&format!("{what}: press"));
        for i in 1..=steps {
            let k = i as f32 / steps as f32;
            let (x, y) = (from.0 + (to.0 - from.0) * k, from.1 + (to.1 - from.1) * k);
            out.extend(self.input(Input::PointerMove { x, y }));
            self.frame(&format!("{what}: move {i}"));
        }
        out.extend(self.input(Input::PointerUp { x: to.0, y: to.1, button }));
        self.pulling = false;
        self.hidden = None;
        self.frame(&format!("{what}: release"));
        self.frame(&format!("{what}: after"));
        emitted(&out)
    }

    fn key(&mut self, what: &str, key: Key, mods: Modifiers) -> Vec<String> {
        let out = self.input(Input::Key { key, pressed: true, mods });
        self.frame(what);
        emitted(&out)
    }

    fn undo(&mut self, what: &str) {
        assert!(rf_nodegraph::undo(&mut self.ui, self.g), "{what}: nothing to undo");
        self.frame(what);
        self.frame(what);
    }

    fn place(&self, id: &str) -> (f64, f64) {
        (num(&self.ui, id, "x"), num(&self.ui, id, "y"))
    }
}

fn emitted(actions: &[renderfi::Action]) -> Vec<String> {
    actions.iter().filter(|a| a.event == "emit" && &*a.name != "graph.view").map(|a| format!("{} {}", a.name, a.payload.as_str().unwrap_or(""))).collect()
}

#[test]
fn a_dragged_node_is_drawn_with_its_wires_in_every_frame() {
    let mut t = setup();
    let from = t.title("noise");
    let out = t.drag("drag noise", from, (from.0 + 87.0, from.1 + 61.0), 12, PointerButton::Primary, NONE);
    assert_eq!(out, vec!["graph.select noise", "graph.move noise 40 40 127 101"]);
    assert_eq!(t.place("noise"), (127.0, 101.0));
    // the other end: a node with two wires
    let from = t.title("mix");
    t.drag("drag mix", from, (from.0 - 40.0, from.1 + 30.0), 6, PointerButton::Primary, NONE);
    assert_eq!(t.place("mix"), (260.0, 110.0));
    t.undo("undo mix");
    assert_eq!(t.place("mix"), (300.0, 80.0));
    t.undo("undo noise");
    assert_eq!(t.place("noise"), (40.0, 40.0));
}

#[test]
fn selected_nodes_move_together() {
    let mut t = setup();
    let (noise, mix) = (t.title("noise"), t.title("mix"));
    t.drag("select noise", noise, noise, 0, PointerButton::Primary, NONE);
    let out = t.drag("add mix", mix, mix, 0, PointerButton::Primary, SHIFT);
    assert_eq!(out, vec!["graph.select noise mix"]);
    let out = t.drag("drag both", mix, (mix.0 + 50.0, mix.1 + 40.0), 10, PointerButton::Primary, NONE);
    assert_eq!(out, vec!["graph.move noise 40 40 90 80;mix 300 80 350 120"]);
    t.undo("undo both");
    assert_eq!((t.place("noise"), t.place("mix")), ((40.0, 40.0), (300.0, 80.0)));
}

#[test]
fn a_box_selects_and_a_click_on_the_background_clears() {
    let mut t = setup();
    let out = t.drag("box", (25.0, 25.0), (500.0, 240.0), 8, PointerButton::Primary, SHIFT);
    assert_eq!(out, vec!["graph.select noise mix noise.out->mix.a"]);
    let out = t.drag("click", (580.0, 400.0), (580.0, 400.0), 0, PointerButton::Primary, NONE);
    assert_eq!(out, vec!["graph.select "]);
}

#[test]
fn a_new_wire_is_pulled_from_a_port_and_dropped_on_another() {
    let mut t = setup();
    t.pulling = true;
    let (from, to) = (t.mid("noise-out"), t.mid("out-in"));
    let out = t.drag("new wire", from, to, 10, PointerButton::Primary, NONE);
    assert_eq!(out, vec!["graph.connect noise.out->out.in"]);
    // dropped on nothing: no wire
    t.pulling = true;
    let from = t.mid("mix-out");
    let out = t.drag("wire to nothing", from, (from.0 + 40.0, from.1 + 120.0), 6, PointerButton::Primary, NONE);
    assert!(out.is_empty(), "{out:?}");
    t.undo("undo the new wire");
}

#[test]
fn a_wire_is_moved_to_another_port_or_taken_off() {
    let mut t = setup();
    t.pulling = true;
    t.hidden = t.ui.find("e1");
    let (a, b) = (t.mid("mix-a"), t.mid("mix-b"));
    let out = t.drag("rewire", a, b, 6, PointerButton::Primary, NONE);
    assert_eq!(out, vec!["graph.reconnect noise.out->mix.a noise.out->mix.b"]);
    t.pulling = true;
    t.hidden = t.ui.find("e1");
    let b = t.mid("mix-b");
    let out = t.drag("take off", b, (b.0 - 60.0, b.1 + 90.0), 6, PointerButton::Primary, NONE);
    assert_eq!(out, vec!["graph.delete noise.out->mix.b"]);
    t.undo("undo take off");
    t.undo("undo rewire");
    assert_eq!(word(&t.ui, t.ui.find("e1").unwrap(), "to"), "mix.a");
}

#[test]
fn pan_and_zoom_move_nodes_and_wires_together() {
    let mut t = setup();
    let out = t.drag("pan", (580.0, 380.0), (180.0, 330.0), 10, PointerButton::Primary, NONE);
    assert!(out.is_empty(), "{out:?}");
    // the node that was out of view comes into view
    let content = t.ui.layout(t.g).unwrap().content;
    let far = t.ui.screen_rect(t.ui.find("far").unwrap()).unwrap();
    assert!(far.x < content.x + content.width, "{far:?}");
    // the middle button pans too
    t.drag("pan middle", (300.0, 300.0), (360.0, 320.0), 5, PointerButton::Middle, NONE);
    // the wheel zooms in and out, and far out (boxes only)
    for (i, dy) in [-120.0, -120.0, 240.0, 600.0, 400.0, -1000.0].into_iter().enumerate() {
        t.input(Input::PointerMove { x: 320.0, y: 200.0 });
        t.input(Input::Wheel { dx: 0.0, dy });
        t.frame(&format!("wheel {i}"));
    }
    // a node dragged while zoomed
    let from = t.title("noise");
    t.drag("drag zoomed", from, (from.0 + 30.0, from.1 + 30.0), 5, PointerButton::Primary, NONE);
}

#[test]
fn a_node_dragged_past_the_edge_and_back() {
    let mut t = setup();
    let from = t.title("out");
    // out past the bottom right corner, then back
    t.input(Input::PointerMove { x: from.0, y: from.1 });
    t.input(Input::PointerDown { x: from.0, y: from.1, button: PointerButton::Primary, mods: NONE });
    t.frame("press");
    for (i, (x, y)) in [(500.0, 400.0), (640.0, 440.0), (700.0, 520.0), (900.0, 700.0), (500.0, 380.0), (from.0 + 20.0, from.1 - 50.0)].into_iter().enumerate() {
        t.input(Input::PointerMove { x, y });
        t.frame(&format!("edge move {i}"));
        // the node follows the pointer, also outside the graph and the window
        let r = t.ui.screen_rect(t.ui.find("out").unwrap()).unwrap();
        let content = t.ui.layout(t.g).unwrap().content;
        assert_eq!((r.x - content.x, r.y - content.y), (300.0 + x - from.0, 260.0 + y - from.1), "edge move {i}");
    }
    t.input(Input::PointerUp { x: from.0 + 20.0, y: from.1 - 50.0, button: PointerButton::Primary });
    t.frame("release");
    assert_eq!(t.place("out"), (320.0, 210.0));
}

#[test]
fn a_selected_node_out_of_view_comes_into_view_while_dragged() {
    let mut t = setup();
    // select all (far is out of view), then drag to the left: far comes in
    t.drag("focus", (580.0, 400.0), (580.0, 400.0), 0, PointerButton::Primary, NONE);
    let out = t.key("select all", Key::Char('a'), Modifiers { ctrl: true, ..NONE });
    assert_eq!(out, vec!["graph.select noise mix out far"]);
    let from = t.title("mix");
    t.drag("drag all left", from, (from.0 - 400.0, from.1), 10, PointerButton::Primary, NONE);
    assert_eq!(t.place("far"), (500.0, 100.0));
    t.undo("undo");
    assert_eq!(t.place("far"), (900.0, 100.0));
}

#[test]
fn escape_puts_a_dragged_node_back() {
    let mut t = setup();
    let from = t.title("noise");
    t.input(Input::PointerMove { x: from.0, y: from.1 });
    t.input(Input::PointerDown { x: from.0, y: from.1, button: PointerButton::Primary, mods: NONE });
    t.frame("press");
    for i in 1..=4 {
        t.input(Input::PointerMove { x: from.0 + 20.0 * i as f32, y: from.1 + 10.0 * i as f32 });
        t.frame(&format!("move {i}"));
    }
    t.key("escape", Key::Escape, NONE);
    t.input(Input::PointerUp { x: from.0 + 80.0, y: from.1 + 40.0, button: PointerButton::Primary });
    t.frame("release");
    assert_eq!(t.place("noise"), (40.0, 40.0));
    let r = t.ui.screen_rect(t.ui.find("noise").unwrap()).unwrap();
    let content = t.ui.layout(t.g).unwrap().content;
    assert_eq!((r.x - content.x, r.y - content.y), (40.0, 40.0));
}

#[test]
fn the_arrow_keys_move_the_selection() {
    let mut t = setup();
    let noise = t.title("noise");
    t.drag("select", noise, noise, 0, PointerButton::Primary, NONE);
    for i in 0..4 {
        t.key(&format!("right {i}"), Key::Right, NONE);
    }
    assert_eq!(t.place("noise"), (80.0, 40.0));
}

#[test]
fn a_group_moves_its_child_and_a_grip_resizes_a_node() {
    let page = PAGE.replace(
        "<graph-edge id=\"e2\"",
        r##"<graph-node id="group" type="group" x="20" y="200" w="240" h="150"><text>Group</text></graph-node>
    <graph-node id="kid" parent="group" x="40" y="240"><text class="node-title">Kid</text>
      <box class="node-row"><node-port id="kid-in" name="in" side="left"/><text>In</text></box>
      <node-resizer id="grip"/></graph-node>
    <graph-edge id="e3" from="mix.out" to="kid.in"/>
    <graph-edge id="e2""##,
    );
    let mut t = setup_with(&page);
    // the grip: the node grows, its wire stays at its port
    let grip = t.mid("grip");
    t.drag("resize", grip, (grip.0 + 40.0, grip.1 + 30.0), 6, PointerButton::Primary, NONE);
    // the group takes its child and the child's wire along
    let r = t.ui.screen_rect(t.ui.find("group").unwrap()).unwrap();
    let from = (r.x + r.width - 10.0, r.y + 10.0);
    let out = t.drag("drag group", from, (from.0 + 60.0, from.1 + 20.0), 8, PointerButton::Primary, NONE);
    assert_eq!(out, vec!["graph.select group", "graph.move group 20 200 80 220;kid 40 240 100 260"]);
    t.undo("undo the group");
    assert_eq!((t.place("group"), t.place("kid")), ((20.0, 200.0), (40.0, 240.0)));
}

/// The boxes a minimap draws (inside its screen box), sorted.
fn minimap(t: &mut T) -> Vec<[i32; 4]> {
    let map = t.ui.screen_rect(t.ui.find("map").unwrap()).unwrap();
    let flat = t.ui.display_list().flatten();
    let mut out: Vec<[i32; 4]> = flat
        .cmds
        .iter()
        .filter_map(|c| match c {
            Cmd::Rect { rect: r, .. } if r.x >= map.x && r.y >= map.y && r.x + r.width <= map.x + map.width && r.y + r.height <= map.y + map.height => Some([r.x, r.y, r.width, r.height].map(|v| (v * 4.0).round() as i32)),
            _ => None,
        })
        .collect();
    out.sort_unstable();
    out
}

#[test]
fn the_minimap_follows_a_drag_frame_by_frame() {
    let mut t = setup_with(&PAGE.replace("</node-graph>", "<graph-minimap id=\"map\" place=\"top-right\"/></node-graph>"));
    let from = t.title("noise");
    t.input(Input::PointerMove { x: from.0, y: from.1 });
    t.input(Input::PointerDown { x: from.0, y: from.1, button: PointerButton::Primary, mods: NONE });
    t.frame("press");
    let start = minimap(&mut t);
    assert!(start.len() >= 4, "the nodes and the view: {start:?}");
    let mut last = start.clone();
    for i in 1..=6 {
        t.input(Input::PointerMove { x: from.0 + 15.0 * i as f32, y: from.1 + 25.0 * i as f32 });
        t.frame(&format!("move {i}"));
        let now = minimap(&mut t);
        assert_ne!(now, last, "move {i}: the minimap shows the node where it was");
        last = now;
    }
    t.input(Input::PointerUp { x: from.0 + 90.0, y: from.1 + 150.0, button: PointerButton::Primary });
    t.frame("release");
    // the drop writes x and y: the minimap shows what it showed in the last move
    assert_eq!(minimap(&mut t), last, "the minimap of the last move is the minimap after the drop");
    assert_eq!(t.place("noise"), (130.0, 190.0));
    // Escape in a drag: the minimap shows the node back at its place
    let from = t.title("noise");
    t.input(Input::PointerMove { x: from.0, y: from.1 });
    t.input(Input::PointerDown { x: from.0, y: from.1, button: PointerButton::Primary, mods: NONE });
    t.frame("press again");
    let before = minimap(&mut t);
    t.input(Input::PointerMove { x: from.0 + 60.0, y: from.1 + 10.0 });
    t.frame("move again");
    assert_ne!(minimap(&mut t), before);
    t.key("escape", Key::Escape, NONE);
    assert_eq!(minimap(&mut t), before, "after Escape the minimap shows the node at its place");
}
