//! The display list built from kept pieces against one built in one piece.
//! A UI gets random changes of every kind that can change the picture:
//! the tree, styles, text, hover, scrolling, the caret and the selection,
//! transforms, transitions and animations, native widgets that repaint,
//! drawings and pixels replaced from outside, the scale, tool overlays.
//! After each step the frame's list must be equal, command for command, to
//! a list made from nothing (`Ui::flat_display_list`).

use crate::incremental_tests::{change, live, new_ui, type_name};
use crate::native::{Event, Handled, NativeWidget, Painter, Size, WidgetCx};
use crate::*;
use rf_util::Rng;

const MORE_CSS: &str = "
    @keyframes turn { from { transform: rotate(0deg) } to { transform: rotate(40deg) } }
    @keyframes pulse { from { opacity: 1 } 50% { opacity: 0.3 } to { opacity: 1 } }
    @keyframes slide { from { transform: translate(0px, 0px) } to { transform: translate(30px, 4px) } }
    .turning { animation: turn 700ms linear infinite }
    .pulsing { animation: pulse 500ms linear infinite }
    .sliding { animation: slide 900ms linear infinite }
    .turned { transform: rotate(8deg) }
    .moved { transform: translate(5px, 3.5px) }
    .small { transform: scale(0.8) }
    .glide { transition: layout 300ms linear, opacity 200ms linear }
    .soft { transition: opacity 200ms linear, background-color 300ms linear, transform 250ms linear }
    .dim { opacity: 0.4; background-color: #503020 }
    .scroller { overflow: scroll; height: 70; flex-shrink: 0 }
    .tall { height: 150; flex-shrink: 0 }
    .shadow { box-shadow: 2px 3px 6px #000000; border-radius: 4; border-width: 1; border-color: #ffffff }
    canvas { width: 40; height: 30 }
    image { width: 24; height: 24 }
";

const MORE_CLASSES: &[&str] = &["turning", "pulsing", "sliding", "turned", "moved", "small", "glide", "soft", "dim", "scroller", "tall", "shadow"];

/// A native widget that draws a counter. A press adds one and asks for a
/// repaint; while the counter is odd it also asks for frames and counts
/// them.
struct Blinker {
    presses: u32,
    frames: u32,
}

impl NativeWidget for Blinker {
    fn measure(&mut self, _cx: &mut WidgetCx, _available: Size) -> Option<Size> {
        Some(Size::new(30.0, 12.0))
    }
    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        let s = cx.size();
        p.rect(native::Rect::new(0.0, 0.0, s.width, s.height), 0xFF20_3040);
        p.rect(native::Rect::new(0.0, 0.0, 1.0 + (self.presses % 7) as f32 * 3.0, 4.0), 0xFFFF_FFFF);
        p.rect(native::Rect::new(0.0, 5.0, 1.0 + (self.frames % 9) as f32 * 2.0, 4.0), 0xFF00_FF00);
    }
    fn event(&mut self, cx: &mut WidgetCx, e: &Event) -> Handled {
        match e {
            Event::PointerDown { .. } => {
                self.presses += 1;
                cx.request_repaint();
                if self.presses % 2 == 1 {
                    cx.request_frame();
                }
                Handled::Yes
            }
            Event::Frame { .. } => {
                self.frames += 1;
                cx.request_repaint();
                if self.presses % 2 == 1 {
                    cx.request_frame();
                }
                Handled::Yes
            }
            _ => Handled::No,
        }
    }
}

/// A native widget that places its children in a column and moves them
/// all to the right with a press, without a layout (`WidgetCx::move_child`,
/// as a node graph drags its nodes).
struct Shifter {
    at: f32,
}

impl NativeWidget for Shifter {
    fn places_children(&self) -> bool {
        true
    }
    fn measure(&mut self, _cx: &mut WidgetCx, _available: Size) -> Option<Size> {
        Some(Size::new(90.0, 60.0))
    }
    fn paint(&mut self, _cx: &mut WidgetCx, _p: &mut Painter) {}
    fn layout(&mut self, _cx: &mut WidgetCx, size: Size, children: &mut native::Children) {
        let mut y = 0.0;
        for i in 0..children.len() {
            let s = children.measure(i, Size::new(size.width, f32::INFINITY));
            children.place_with(i, native::Rect::new(0.0, y, s.width, s.height), native::matrix::translate(self.at, 0.0, 0.0), 1.0);
            y += s.height;
        }
    }
    fn event(&mut self, cx: &mut WidgetCx, e: &Event) -> Handled {
        match e {
            Event::PointerDown { .. } => {
                self.at = (self.at + 3.5) % 20.0;
                let count = cx.context().node(cx.node()).map_or(0, |n| n.children.len());
                for i in 0..count {
                    cx.move_child(i, native::matrix::translate(self.at, 0.0, 0.0), 1.0);
                }
                Handled::Yes
            }
            _ => Handled::No,
        }
    }
}

fn ui() -> Ui {
    let mut ui = new_ui();
    ui.register_native("blinker", "box", Vec::new(), &[], |_| Box::new(Blinker { presses: 0, frames: 0 })).unwrap();
    ui.register_native("shifter", "box", Vec::new(), &[], |_| Box::new(Shifter { at: 0.0 })).unwrap();
    ui.set_stylesheet("more", MORE_CSS).unwrap();
    ui
}

fn drawing(r: &mut Rng) -> canvas::Drawing {
    let mut d = canvas::Drawing::new();
    d.fill_rect(1.0, 1.0, 5.0 + r.below(20) as f32, 6.0, 0xFF30_80FF);
    d.move_to(0.0, 0.0).line_to(r.below(30) as f32, 20.0).stroke(0xFFFF_FFFF, 1.5);
    d
}

struct State {
    size: (f32, f32),
    time: f64,
    scale: f32,
}

/// One random change that only the picture can see, or one of the tree.
fn step(r: &mut Rng, ui: &mut Ui, st: &mut State) {
    let nodes = live(ui);
    let n = *r.pick(&nodes);
    let ty = type_name(ui, n);
    let holds_boxes = !matches!(ty.as_str(), "text" | "span" | "i" | "b" | "input" | "textarea");
    let none = Modifiers::default();
    match r.below(40) {
        // the tree, styles, text, hover, the window size
        0..=13 => drop(change(r, &mut [ui], &mut st.size)),
        14..=16 => drop(ui.toggle_class(n, r.pick(MORE_CLASSES))),
        // scrolling: an offset set from code, and the wheel over a point
        17 | 18 => ui.set_scroll_offset(n, r.below(40) as f32, r.below(120) as f32 * 0.5),
        19 => {
            let (x, y) = (r.below(st.size.0 as usize) as f32, r.below(st.size.1 as usize) as f32);
            ui.input(Input::PointerMove { x, y });
            ui.input(Input::Wheel { dx: 0.0, dy: r.below(60) as f32 - 20.0 });
        }
        // time: transitions and animations move
        20..=23 => {
            st.time += *r.pick(&[0.016, 0.016, 0.05, 0.12, 0.4]);
            ui.set_time(st.time);
        }
        // text fields: focus, typing, the caret, the selection, a composition
        24 => {
            let fields: Vec<NodeId> = nodes.iter().copied().filter(|&n| matches!(type_name(ui, n).as_str(), "input" | "textarea")).collect();
            ui.focus(if fields.is_empty() || r.one_in(4) { None } else { Some(*r.pick(&fields)) });
        }
        25 => drop(ui.input(Input::Text((*r.pick(&["a", "xy ", "\n", "long words here"])).to_string()))),
        26 | 27 => {
            let key = r.pick(&[Key::Left, Key::Right, Key::Home, Key::End, Key::Backspace, Key::Up, Key::Down]).clone();
            let mods = Modifiers { shift: r.one_in(2), ..none };
            ui.input(Input::Key { key, pressed: true, mods });
        }
        28 => drop(ui.input(Input::ImePreedit((*r.pick(&["", "ka", "kan"])).to_string()))),
        // a press: focus, carets by pointer, native widgets
        29 | 30 => {
            let (x, y) = (r.below(st.size.0 as usize) as f32, r.below(st.size.1 as usize) as f32);
            ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: none });
            ui.input(Input::PointerUp { x, y, button: PointerButton::Primary });
        }
        // new nodes that show things from outside the tree, and native ones
        31 | 32 if holds_boxes => {
            let kind = *r.pick(&["canvas", "image", "blinker", "blinker", "shifter"]);
            let c = ui.context_mut().create(kind).unwrap();
            if kind == "shifter" {
                // (children for it to move: a box with a text)
                let b = ui.add(Some(c), "box", "padding: 2; background-color: #406080").unwrap();
                ui.add_text(b, "moved", "").unwrap();
            } else if kind != "blinker" {
                ui.set(c, "src", *r.pick(&["one", "two", "none"])).unwrap();
            }
            ui.insert_child(n, r.below(4), c).unwrap();
        }
        // a drawing or pixels replaced, made or removed
        33 | 34 => ui.set_drawing(r.pick(&["one", "two"]), &drawing(r)),
        35 => ui.remove_drawing(r.pick(&["one", "two"])),
        36 | 37 => {
            let side = if r.one_in(5) { 3 } else { 2 };
            let color = 0xFF00_0000 | r.bits() as u32;
            ui.set_image(r.pick(&["one", "two"]), side, side, vec![color; (side * side) as usize]);
        }
        38 => {
            st.scale = *r.pick(&[1.0, 1.0, 2.0, 1.5]);
            ui.set_pixel_scale(st.scale);
        }
        // overlays of tools
        _ => match r.below(3) {
            0 => ui.set_debug_overlay(r.one_in(2)),
            1 => ui.set_highlight(r.one_in(2).then(|| Highlight::new(n))),
            _ => ui.set_marks(if r.one_in(2) { Vec::new() } else { vec![Mark::Fill { rect: Rect::new(3.0, 4.0, r.below(50) as f32, 9.0), color: 0xFFFF_0000, radius: 0.0 }] }),
        },
    }
}

#[track_caller]
pub(crate) fn check(ui: &mut Ui, what: &str) {
    // (making a list can scroll the caret into view, which asks for one
    // more list: go on until that has settled)
    for _ in 0..4 {
        let before = ui.frame.paint_state(&ui.ctx);
        ui.display_list();
        if ui.frame.paint_state(&ui.ctx) == before {
            break;
        }
    }
    // (the cache number of a layer counts its recordings, not what it shows)
    let no_cache = |mut list: rf_render::DisplayList| {
        for c in &mut list.cmds {
            if let rf_render::Cmd::PushLayer(layer) = c {
                layer.cache = None;
            }
        }
        list
    };
    let kept = no_cache(ui.display_list().flatten());
    // (the flat list still shares what native widgets and canvases drew)
    let flat = no_cache(ui.flat_display_list().flatten());
    if kept != flat {
        let at = kept.cmds.iter().zip(&flat.cmds).position(|(a, b)| a != b).unwrap_or(kept.len().min(flat.len()));
        panic!("{what}: the kept list differs at command {at} of {} (flat: {})\n kept: {:?}\n flat: {:?}", kept.len(), flat.len(), kept.cmds.get(at), flat.cmds.get(at));
    }
    // and the flat build left the frame's own list alone
    assert!(no_cache(ui.display_list().flatten()) == flat, "{what}: the list changed without a change");
    ink_check(ui, what);
    gpu_check(ui, what);
}

thread_local! {
    /// Two GPU builders that get every list of this thread's test: one
    /// keeps the instances of the pieces it saw before, one keeps nothing.
    static GPU: std::cell::RefCell<(rf_render::gpu::Builder, rf_render::gpu::Builder)> = {
        let (mut kept, mut full) = (rf_render::gpu::Builder::new(Default::default()), rf_render::gpu::Builder::new(Default::default()));
        kept.set_keep(true);
        full.set_keep(false);
        std::cell::RefCell::new((kept, full))
    };
}

/// The GPU builder makes the same frame from the list of kept pieces with
/// the instances it kept from the lists before as with a full walk
/// (rf-render `gpu/keep.rs`): the same bytes for a backend.
fn gpu_check(ui: &mut Ui, what: &str) {
    let list = ui.display_list().clone();
    GPU.with(|gpu| {
        let (kept, full) = &mut *gpu.borrow_mut();
        kept.build(&list, ui.fonts(), 480, 600, 1.0);
        full.build(&list, ui.fonts(), 480, 600, 1.0);
        let (a, b) = (kept.frame(), full.frame());
        let bytes = rf_render::gpu::as_bytes::<rf_render::gpu::Instance>;
        let clips = rf_render::gpu::as_bytes::<rf_render::gpu::Clip>;
        let same = bytes(a.instances) == bytes(b.instances) && clips(a.clips) == clips(b.clips) && a.batches == b.batches && a.steps == b.steps && a.layers == b.layers;
        assert!(
            same,
            "{what}: the GPU frame made with kept instances differs from a full build: {} and {} instances (the first that differs: {:?}), {} and {} clip entries, {} and {} batches",
            a.instances.len(),
            b.instances.len(),
            a.instances.iter().zip(b.instances).position(|(x, y)| bytes(std::slice::from_ref(x)) != bytes(std::slice::from_ref(y))),
            a.clips.len(),
            b.clips.len(),
            a.batches.len(),
            b.batches.len()
        );
        kept.uploads_done();
        full.uploads_done();
    });
}

/// The ink bounds kept from update to update are the ones made from
/// nothing, and a hit test that skips subtrees by them finds the node
/// that a walk over every node finds.
#[track_caller]
pub(crate) fn ink_check(ui: &mut Ui, what: &str) {
    ui.frame.ink_check(&ui.ctx, what);
    for k in 0..48 {
        let (x, y) = (7.0 + 23.0 * (k % 8) as f32 + k as f32, 5.0 + 37.0 * (k / 8) as f32);
        let pruned = ui.hit_test(x, y);
        ui.frame.hit_all = true;
        let all = ui.hit_test(x, y);
        ui.frame.hit_all = false;
        assert_eq!(pruned, all, "{what}: hit test at {x} {y}");
    }
}

#[test]
fn kept_pieces_match_a_list_made_from_nothing() {
    // (`RF_SEED`: other cases)
    let mut r = Rng::new(rf_util::env::number("RF_SEED").unwrap_or(0x51ED_270B_1C0F_FEE5));
    let (mut pieces, mut lists) = (0usize, 0usize);
    for case in 0..90 {
        let mut ui = ui();
        // every second case with pieces of small subtrees too: more edges
        if case % 2 == 1 {
            ui.frame.keep_from(2);
        }
        let mut st = State { size: (480.0, 600.0), time: 0.0, scale: 1.0 };
        let mut seen = ui.frame.paint_state(&ui.ctx);
        for round in 0..200 {
            for _ in 0..1 + r.below(if round < 12 { 8 } else { 3 }) {
                step(&mut r, &mut ui, &mut st);
                // sometimes a list between two changes, without an update
                // (a list is only made again when `paint_state` says so: a
                // change that waits for the update shows after it)
                if r.one_in(6) && ui.frame.paint_state(&ui.ctx) != seen {
                    check(&mut ui, &format!("case {case}, round {round}, no update"));
                    seen = ui.frame.paint_state(&ui.ctx);
                }
            }
            ui.update(st.size.0, st.size.1);
            check(&mut ui, &format!("case {case}, round {round}"));
            seen = ui.frame.paint_state(&ui.ctx);
            pieces += ui.frame.kept_pieces();
            lists += 1;
        }
    }
    assert!(pieces * 2 > lists, "the lists must be made of pieces ({pieces} in {lists} lists)");
}

/// A change in one row of a big list records that row and the path to the
/// root again; every other row's piece is the same list as before.
#[test]
fn a_new_list_records_what_changed() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("main", ".row { flex-direction: row; height: 20; flex-shrink: 0 } .cell { width: 50 }").unwrap();
    let root = ui.add(None, "box", "flex-direction: column").unwrap();
    ui.set_root(root).unwrap();
    let mut cells = Vec::new();
    for _ in 0..100 {
        let row = ui.add(Some(root), "box", "background-color: #202020").unwrap();
        ui.set(row, "class", "row").unwrap();
        for i in 0..12 {
            let cell = ui.add_text(row, &format!("cell {i}"), "").unwrap();
            ui.set(cell, "class", "cell").unwrap();
            cells.push(cell);
        }
    }
    ui.update(800.0, 2000.0);
    // The first list is made in one piece. A subtree becomes a piece when
    // it is recorded a second time with nothing changed in it.
    assert!(ui.display_list().cmds.iter().all(|c| !matches!(c, rf_render::Cmd::List { .. })));
    for color in ["#101010", "#181818"] {
        ui.set_style(root, &format!("flex-direction: column; background-color: {color}")).unwrap();
        ui.update(800.0, 2000.0);
        check(&mut ui, "a change of the root");
    }
    let lists = |ui: &mut Ui| -> Vec<std::sync::Arc<DisplayList>> { ui.display_list().cmds.iter().filter_map(|c| if let rf_render::Cmd::List { list, .. } = c { Some(list.clone()) } else { None }).collect() };
    let before = lists(&mut ui);
    assert_eq!(before.len(), 100, "one piece per row");
    assert_eq!(ui.frame.stats.commands, 100 * 13 + 1);

    ui.set_style(cells[12 * 40 + 3], "color: #ff0000").unwrap();
    ui.update(800.0, 2000.0);
    let after = lists(&mut ui);
    let is_old = |l: &std::sync::Arc<DisplayList>| before.iter().any(|b| std::sync::Arc::ptr_eq(b, l));
    // the changed row is recorded again, into the frame's own list: what
    // changed once will likely change again
    assert_eq!(after.len(), 99);
    assert!(after.iter().all(is_old), "the other rows keep their pieces");
    assert_eq!(ui.frame.stats.commands, 100 * 13 + 1);
    check(&mut ui, "after a color change");

    // the next list, with a change elsewhere: the row gets a piece again
    ui.set_style(root, "flex-direction: column; background-color: #202020").unwrap();
    ui.update(800.0, 2000.0);
    let later = lists(&mut ui);
    assert_eq!(later.len(), 100);
    assert_eq!(later.iter().filter(|l| is_old(l)).count(), 99);
    check(&mut ui, "after a change of the root");
}
