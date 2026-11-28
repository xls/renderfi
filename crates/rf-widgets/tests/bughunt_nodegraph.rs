//! Bug hunt: the node graph. Each `#[ignore]`d test fails because of a
//! real bug.

use renderfi::{Input, Key, Modifiers, NodeId, PointerButton, Ui};
use rf_util::Rng;
use rf_widgets::nodegraph::{self, Graph};

const PAGE: &str = "<box style=\"padding: 20\"><node-graph id=\"g\" style=\"width: 600; height: 400\" \
    src=\"node noise 'Noise' 40 40 in: scale out: value; node mix 'Mix' 260 60 in: a b out: color; wire noise.value mix.a\"/></box>";

const NONE: Modifiers = Modifiers { shift: false, ctrl: false, alt: false, logo: false };

fn setup() -> (Ui, NodeId) {
    let mut ui = Ui::with_threads(1);
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::unstyled()).unwrap();
    let root = ui.load_markup(PAGE).unwrap();
    ui.set_root(root).unwrap();
    frame(&mut ui);
    let g = ui.find("g").unwrap();
    (ui, g)
}

fn frame(ui: &mut Ui) {
    ui.update(640.0, 440.0);
    ui.display_list();
}

fn down(ui: &mut Ui, at: (f32, f32)) {
    ui.input(Input::PointerMove { x: at.0, y: at.1 });
    ui.input(Input::PointerDown { x: at.0, y: at.1, button: PointerButton::Primary, mods: NONE });
}

fn up(ui: &mut Ui, at: (f32, f32)) {
    ui.input(Input::PointerUp { x: at.0, y: at.1, button: PointerButton::Primary });
}

fn key(ui: &mut Ui, k: Key) {
    ui.input(Input::Key { key: k, pressed: true, mods: NONE });
}

// the widget's content box starts at (20, 20)
const MIX_TITLE: (f32, f32) = (20.0 + 260.0 + 60.0, 20.0 + 60.0 + 10.0);
const MIX_OUT: (f32, f32) = (20.0 + 260.0 + 150.0, 20.0 + 60.0 + 24.0 + 12.0);

/// BUG: Delete removes the selected node but leaves the drag that holds
/// it (`Drag::Node { node: index }`). A press on a node selects it and
/// starts the drag; Delete while the button is down, then any pointer
/// move, indexes the node list with the index of the removed node: out of
/// bounds (the pressed node is always the last one, so always).
#[test]
#[ignore = "bug: Delete while a node is held, then a pointer move, panics (index out of bounds)"]
fn delete_the_node_under_the_pointer_while_it_is_held() {
    let (mut ui, g) = setup();
    down(&mut ui, MIX_TITLE);
    key(&mut ui, Key::Delete);
    ui.input(Input::PointerMove { x: MIX_TITLE.0 + 20.0, y: MIX_TITLE.1 + 10.0 });
    up(&mut ui, (MIX_TITLE.0 + 20.0, MIX_TITLE.1 + 10.0));
    frame(&mut ui);
    assert_eq!(nodegraph::graph(&mut ui, g).unwrap().nodes.len(), 1);
}

/// BUG: the same with a wire: the drag keeps `from: (node index, port)`.
/// Select a node, pull a wire out of its output, press Delete: the node
/// is gone, the loose wire still points at its index. The next paint (or
/// the drop on an input) indexes the node list out of bounds.
#[test]
#[ignore = "bug: Delete while a wire is pulled from the selected node panics (index out of bounds)"]
fn delete_the_node_a_pulled_wire_starts_at() {
    let (mut ui, g) = setup();
    // select Mix
    down(&mut ui, MIX_TITLE);
    up(&mut ui, MIX_TITLE);
    // pull a wire from its output
    down(&mut ui, MIX_OUT);
    ui.input(Input::PointerMove { x: MIX_OUT.0 + 40.0, y: MIX_OUT.1 + 40.0 });
    key(&mut ui, Key::Delete);
    frame(&mut ui);
    // drop it on the input of the node that is left
    let noise_in = (20.0 + 40.0, 20.0 + 40.0 + 24.0 + 12.0);
    ui.input(Input::PointerMove { x: noise_in.0, y: noise_in.1 });
    frame(&mut ui);
    up(&mut ui, noise_in);
    frame(&mut ui);
    assert_eq!(nodegraph::graph(&mut ui, g).unwrap().nodes.len(), 1);
}

/// Probe: random input on a graph, with the graph replaced now and then.
#[test]
fn fuzz_node_graph() {
    let keys = [Key::Delete, Key::Backspace, Key::Escape, Key::Char('f'), Key::Tab, Key::Enter];
    for seed in 1..30u64 {
        let mut rng = Rng::new(seed);
        let (mut ui, g) = setup();
        nodegraph::set_graph(&mut ui, g, nodegraph::sample(9));
        // no Delete while a button is down here: that is the bug above
        let mut held = false;
        for _ in 0..400 {
            let at = (rng.below(640) as f32, rng.below(440) as f32);
            match rng.below(12) {
                0..=3 => {
                    ui.input(Input::PointerMove { x: at.0, y: at.1 });
                }
                4 | 5 => {
                    let button = *rng.pick(&[PointerButton::Primary, PointerButton::Primary, PointerButton::Middle, PointerButton::Secondary]);
                    ui.input(Input::PointerMove { x: at.0, y: at.1 });
                    ui.input(Input::PointerDown { x: at.0, y: at.1, button, mods: NONE });
                    held = true;
                }
                6 | 7 => {
                    for button in [PointerButton::Primary, PointerButton::Middle, PointerButton::Secondary] {
                        ui.input(Input::PointerUp { x: at.0, y: at.1, button });
                    }
                    held = false;
                }
                8 => {
                    let k = rng.pick(&keys).clone();
                    if !(held && matches!(k, Key::Delete | Key::Backspace)) {
                        ui.focus(Some(g));
                        key(&mut ui, k);
                    }
                }
                9 => {
                    ui.input(Input::Wheel { dx: 0.0, dy: *rng.pick(&[-1200.0, -120.0, 120.0, 1200.0]) });
                }
                10 => {
                    if rng.one_in(4) {
                        nodegraph::set_graph(&mut ui, g, nodegraph::sample(rng.below(6)));
                        held = false;
                    }
                }
                _ => {
                    ui.input(Input::PointerLeave);
                }
            }
            frame(&mut ui);
            let _ = ui.dump_accessibility();
            let graph = nodegraph::graph(&mut ui, g).unwrap();
            for w in &graph.wires {
                assert!(w.from.0 < graph.nodes.len() && w.to.0 < graph.nodes.len(), "seed {seed}: a wire to a node that is gone");
                assert!(w.from.1 < graph.nodes[w.from.0].outputs.len() && w.to.1 < graph.nodes[w.to.0].inputs.len(), "seed {seed}: a wire to a port that is not there");
            }
        }
    }
}

/// Probe: the text format takes any text.
#[test]
fn parse_any_text() {
    let words = ["node", "wire", "a", "b", "'", "''", "'x y'", "in:", "out:", ";", "\n", "1", "-5", "nan", "inf", "1e40", "a.b", ".", "a.", ".b", "\u{e9}", " ", "\t", "x"];
    let mut rng = Rng::new(7);
    for _ in 0..5000 {
        let n = rng.below(14);
        let text: String = (0..n).map(|_| format!("{} ", rng.pick(&words))).collect();
        if let Ok(g) = Graph::parse(&text) {
            for w in &g.wires {
                assert!(w.from.0 < g.nodes.len() && w.to.0 < g.nodes.len());
            }
            // a parsed graph can be shown
            if rng.one_in(50) {
                let (mut ui, node) = setup();
                nodegraph::set_graph(&mut ui, node, g);
                frame(&mut ui);
                ui.focus(Some(node));
                key(&mut ui, Key::Char('f'));
                frame(&mut ui);
            }
        }
    }
}
