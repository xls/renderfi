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
    .blurred { filter: blur(2px) }
    .deep { perspective: 300px; transform-style: preserve-3d; transform: rotateY(12deg) }
    canvas { width: 40; height: 30 }
    image { width: 24; height: 24 }
";

const MORE_CLASSES: &[&str] = &["turning", "pulsing", "sliding", "turned", "moved", "small", "glide", "soft", "dim", "scroller", "tall", "shadow", "blurred", "deep"];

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
        crate::incremental_tests::glyphs_placed(&mut list);
        list
    };
    let own = no_cache(ui.display_list().flatten());
    let kept = no_cache(moved_in(ui.display_list()));
    // (the flat list still shares what native widgets and canvases drew)
    let flat = no_cache(moved_in(&ui.flat_display_list()));
    if let Some(at) = first_difference(&kept, &flat) {
        panic!("{what}: the kept list differs at command {at} of {} (flat: {})\n kept: {:?}\n flat: {:?}", kept.len(), flat.len(), kept.cmds.get(at), flat.cmds.get(at));
    }
    // and the flat build left the frame's own list alone
    assert!(no_cache(ui.display_list().flatten()) == own, "{what}: the list changed without a change");
    ink_check(ui, what);
    gpu_check(ui, what);
}

/// The list with no `Cmd::List` in it, as `DisplayList::flatten` makes
/// it, but a nested list is always moved into its place, also inside a
/// transform (where `flatten` puts it in a transform of its own). So the
/// drawing of a native widget that only moved (its old drawing at an
/// offset) is the same as the one drawn again at its new place. A kept
/// piece can hold the old one: nothing in the piece changed, but the
/// widget was drawn again for a place it had for a moment (it scrolled
/// away and back).
fn moved_in(list: &DisplayList) -> DisplayList {
    fn add(list: &DisplayList, out: &mut DisplayList, mut off: (f32, f32), outer: &mut Vec<(f32, f32)>) {
        for c in &list.cmds {
            match c {
                rf_render::Cmd::List { list, offset } => add(list, out, (off.0 + offset.0, off.1 + offset.1), outer),
                rf_render::Cmd::PushTransform { .. } | rf_render::Cmd::PushTransform3d { .. } => {
                    let mut c = c.clone();
                    c.move_by(off.0, off.1);
                    out.cmds.push(c);
                    // (what is inside is in the transform's coordinates)
                    outer.push(off);
                    off = (0.0, 0.0);
                }
                rf_render::Cmd::PopTransform => {
                    off = outer.pop().unwrap_or_default();
                    out.cmds.push(rf_render::Cmd::PopTransform);
                }
                c => {
                    let mut c = c.clone();
                    c.move_by(off.0, off.1);
                    out.cmds.push(c);
                }
            }
        }
    }
    let mut out = DisplayList::new();
    add(list, &mut out, (0.0, 0.0), &mut Vec::new());
    out
}

/// The first command where `a` and `b` differ, if any. Numbers may differ
/// by a thousandth (a list moved into its place adds its offset). A layer,
/// and what is in it, may have numbers that differ by up to a pixel: the
/// kept picture of a layer that moved holds its commands from the old
/// place plus the move, and the one of a layer that moves (an animation)
/// was recorded at another place inside the pixel (a box snapped to the
/// pixel grid there can be a pixel off). The full list records a layer
/// again when a change elsewhere made all kept layer pictures old; a kept
/// piece with the layer in it holds then.
fn first_difference(a: &DisplayList, b: &DisplayList) -> Option<usize> {
    let mut depth = 0;
    let at = a.cmds.iter().zip(&b.cmds).position(|(x, y)| {
        let layer = matches!(x, rf_render::Cmd::PushLayer(_));
        let most = if depth > 0 || layer { 1.001 } else { 1e-3 };
        let same = x == y || crate::incremental_tests::nearly_within(&format!("{x:?}"), &format!("{y:?}"), most);
        depth += layer as i32 - matches!(x, rf_render::Cmd::PopLayer) as i32;
        !same
    });
    at.or((a.len() != b.len()).then_some(a.len().min(b.len())))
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
        // (and half of them with runs moved by an offset, RF_PAINT_MOVES)
        ui.frame.keep_moves(case % 4 >= 2);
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
    // (pieces of single nodes: runs of children have a test of their own)
    ui.frame.keep_runs(false);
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

/// A change in a small row of a long list records the run of that row
/// (kept.rs, "Runs of children"), and a change in a row out of view
/// records no row at all: the other runs are the lists of before.
#[test]
fn a_change_in_a_long_list_records_one_run() {
    let mut ui = Ui::with_threads(1);
    // (a run of two rows is two commands)
    ui.frame.keep_from(2);
    ui.set_stylesheet("main", ".list { flex-direction: column; overflow: scroll; height: 200 } .row { flex-direction: row; height: 20; flex-shrink: 0 } .cell { width: 50 }").unwrap();
    let root = ui.add(None, "box", "flex-direction: column").unwrap();
    ui.set_root(root).unwrap();
    let list = ui.add(Some(root), "box", "").unwrap();
    ui.set(list, "class", "list").unwrap();
    let mut cells = Vec::new();
    for i in 0..200 {
        // (a row is two nodes and one command: smaller than a piece)
        let row = ui.add(Some(list), "box", "").unwrap();
        ui.set(row, "class", "row").unwrap();
        let cell = ui.add_text(row, &format!("cell {i}"), "").unwrap();
        ui.set(cell, "class", "cell").unwrap();
        cells.push(cell);
    }
    let mut k = 0;
    let mut frame = |ui: &mut Ui, cell: NodeId| {
        k += 1;
        ui.set(cell, "text", format!("new {k}")).unwrap();
        ui.update(400.0, 400.0);
        let lists = |ui: &mut Ui| -> Vec<std::sync::Arc<DisplayList>> {
            fn add(list: &DisplayList, out: &mut Vec<std::sync::Arc<DisplayList>>) {
                for c in &list.cmds {
                    if let rf_render::Cmd::List { list, .. } = c {
                        out.push(list.clone());
                        add(list, out);
                    }
                }
            }
            let mut out = Vec::new();
            add(ui.display_list(), &mut out);
            out
        };
        let pieces = lists(ui);
        let stats = ui.stats();
        check(ui, &format!("frame {k}"));
        (stats, pieces)
    };
    for _ in 0..4 {
        frame(&mut ui, cells[3]);
    }
    let (s, before) = frame(&mut ui, cells[3]);
    // ten rows show: the root, the list, and the run of the changed row
    assert!(s.painted <= 2 + 2 * crate::kept::RUN, "{} nodes recorded", s.painted);
    assert!(s.reused >= 10 / crate::kept::RUN - 1, "{} pieces used again", s.reused);
    // a change out of view (the first list after it makes a piece of the
    // run that changed before)
    frame(&mut ui, cells[150]);
    let (s, after) = frame(&mut ui, cells[150]);
    assert!(s.painted <= 2, "{} nodes recorded", s.painted);
    let old = after.iter().filter(|l| before.iter().any(|b| std::sync::Arc::ptr_eq(b, l))).count();
    assert!(old + 1 >= after.len(), "{old} of {} pieces are the ones of before", after.len());

    // The list scrolls by whole pixels: with moves on, the runs in view are
    // used again at an offset; only the rows that come into view and the
    // runs at the edges are recorded.
    ui.frame.keep_moves(true);
    let mut painted = Vec::new();
    for step in 1..=8 {
        ui.set_scroll_offset(list, 0.0, step as f32 * 20.0);
        ui.update(400.0, 400.0);
        ui.display_list();
        painted.push((ui.stats().painted, ui.stats().reused));
        check(&mut ui, &format!("scroll step {step}"));
    }
    // (ten rows show: the root, the list, and at most three runs: the ones
    // at the edges and the run next to one, whose ink (the text reaches a
    // little above its box) was not all in view)
    assert!(painted[3..].iter().all(|&(p, _)| p <= 2 + 3 * 2 * crate::kept::RUN), "nodes recorded and pieces used per step: {painted:?}");
    assert!(painted[3..].iter().all(|&(_, r)| r >= 1), "nodes recorded and pieces used per step: {painted:?}");
}

/// A page that scrolls with a table in it, as web pages are made: the
/// rows are not children of the scroll container (page, content, table,
/// rows). A scroll by whole pixels uses the runs of rows again at an
/// offset, as for a list that scrolls itself: only the rows that come
/// into view and the runs at the edges are recorded.
#[test]
fn rows_below_a_scroll_container_move_with_it_at_any_depth() {
    let mut ui = Ui::with_threads(1);
    ui.frame.keep_from(2);
    ui.frame.keep_moves(true);
    ui.set_stylesheet("main", ".page { flex-direction: column; overflow: scroll; height: 400 } .content { flex-direction: column; padding: 10; flex-shrink: 0 } .table { flex-direction: column; flex-shrink: 0; background-color: #202020 } .row { flex-direction: row; height: 20; flex-shrink: 0 } .cell { width: 50 }").unwrap();
    let root = ui.add(None, "box", "flex-direction: column").unwrap();
    ui.set_root(root).unwrap();
    let page = ui.add(Some(root), "box", "").unwrap();
    ui.set(page, "class", "page").unwrap();
    let content = ui.add(Some(page), "box", "").unwrap();
    ui.set(content, "class", "content").unwrap();
    ui.add_text(content, "A table", "height: 20").unwrap();
    let table = ui.add(Some(content), "box", "").unwrap();
    ui.set(table, "class", "table").unwrap();
    for i in 0..200 {
        let row = ui.add(Some(table), "box", "").unwrap();
        ui.set(row, "class", "row").unwrap();
        let cell = ui.add_text(row, &format!("cell {i}"), "").unwrap();
        ui.set(cell, "class", "cell").unwrap();
    }
    let mut painted = Vec::new();
    for step in 0..=10 {
        ui.set_scroll_offset(page, 0.0, 100.0 + step as f32 * 20.0);
        ui.update(400.0, 400.0);
        ui.display_list();
        painted.push((ui.stats().painted, ui.stats().reused));
        check(&mut ui, &format!("scroll step {step}"));
    }
    // (twenty rows show, two nodes each. A step records the root, the
    // page, the content, the table, and at most four runs: the ones at the
    // edges and the runs next to them, whose ink was not all in view)
    assert!(painted[1].0 >= 40, "the first steps record all rows in view: {painted:?}");
    assert!(painted[4..].iter().all(|&(p, _)| p <= 4 + 4 * 2 * crate::kept::RUN), "nodes recorded and pieces used per step: {painted:?}");
    assert!(painted[4..].iter().all(|&(_, r)| r >= 1), "nodes recorded and pieces used per step: {painted:?}");
    // a scroll by a part of a pixel is painted on the pixel grid (as in
    // browsers): the runs move by whole pixels and are used again
    ui.set_scroll_offset(page, 0.0, 400.5);
    ui.update(400.0, 400.0);
    ui.display_list();
    assert!(ui.stats().reused >= 1, "runs are used again at an offset painted on the pixel grid");
    check(&mut ui, "half a pixel");
}

/// Pixels replaced from outside reach a picture inside a layer whose
/// recording is kept. After a list made with a tree that changed since the
/// update (nothing is kept then), the layer's recording is used again, so
/// the picture is not visited: it must still be known as one that shows
/// pixels from outside. (Found by the random test, seed 101.)
#[test]
fn new_pixels_reach_a_picture_in_a_kept_layer() {
    let mut ui = ui();
    ui.frame.keep_from(2);
    let root = ui.add(None, "box", "flex-direction: column").unwrap();
    ui.set_root(root).unwrap();
    // a layer (it has an opacity) with a picture and some boxes in it
    // (in a box that does not change, so that box gets a kept piece)
    let around = ui.add(Some(root), "box", "flex-direction: column; background-color: #303030").unwrap();
    let layer = ui.add(Some(around), "box", "opacity: 0.8; flex-direction: column").unwrap();
    ui.set_image("one", 2, 2, vec![0xFF10_2030; 4]);
    let image = ui.context_mut().create("image").unwrap();
    ui.set(image, "src", "one").unwrap();
    ui.append_child(layer, image).unwrap();
    for _ in 0..3 {
        ui.add(Some(layer), "box", "height: 8; background-color: #405060").unwrap();
    }
    let other = ui.add(Some(root), "box", "height: 10; background-color: #202020").unwrap();
    for color in ["#101010", "#181818", "#202020"] {
        ui.set_style(other, &format!("height: 10; background-color: {color}")).unwrap();
        ui.update(480.0, 600.0);
        check(&mut ui, "lists that keep the layer");
    }
    // a list while the tree has a change that waits for the update
    let new = ui.add(Some(root), "box", "height: 5").unwrap();
    check(&mut ui, "a list before the update");
    for color in ["#101010", "#181818", "#202020"] {
        ui.set_style(new, &format!("height: 5; background-color: {color}")).unwrap();
        ui.update(480.0, 600.0);
        check(&mut ui, "lists after the update");
    }
    // new pixels of the same size: no update is needed, the list shows them
    ui.set_image("one", 2, 2, vec![0xFFA0_B0C0; 4]);
    check(&mut ui, "new pixels");
    ui.update(480.0, 600.0);
    check(&mut ui, "new pixels, after an update");
}

/// A native widget that draws itself grey while it is disabled.
struct Greys;

impl NativeWidget for Greys {
    fn measure(&mut self, _cx: &mut WidgetCx, _available: Size) -> Option<Size> {
        Some(Size::new(30.0, 12.0))
    }
    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        let s = cx.size();
        let color = if cx.is_disabled() { 0xFF80_8080 } else { 0xFF00_80FF };
        p.rect(native::Rect::new(0.0, 0.0, s.width, s.height), color);
    }
}

/// A native widget below a node that becomes inert is disabled, and draws
/// itself so: its kept piece does not hold. Nothing else in its style
/// changes. (Found by the random test, seed 8.)
#[test]
fn a_widget_below_a_node_that_becomes_inert_is_drawn_again() {
    let mut ui = ui();
    ui.register_native("greys", "box", Vec::new(), &[], |_| Box::new(Greys)).unwrap();
    ui.frame.keep_from(2);
    let root = ui.add(None, "box", "flex-direction: column").unwrap();
    ui.set_root(root).unwrap();
    let around = ui.add(Some(root), "box", "flex-direction: column; background-color: #303030").unwrap();
    let w = ui.context_mut().create("greys").unwrap();
    ui.append_child(around, w).unwrap();
    let other = ui.add(Some(root), "box", "height: 10").unwrap();
    for color in ["#101010", "#181818", "#202020"] {
        ui.set_style(other, &format!("height: 10; background-color: {color}")).unwrap();
        ui.update(480.0, 600.0);
        check(&mut ui, "before");
    }
    let grey = |ui: &mut Ui| ui.display_list().flatten().cmds.iter().any(|c| matches!(c, rf_render::Cmd::Rect { fill: rf_render::Fill::Solid(0xFF80_8080), .. }));
    assert!(!grey(&mut ui));
    ui.set(root, "inert", true).unwrap();
    ui.update(480.0, 600.0);
    check(&mut ui, "inert");
    assert!(grey(&mut ui), "the widget draws itself disabled");
    ui.set(root, "inert", false).unwrap();
    ui.update(480.0, 600.0);
    check(&mut ui, "not inert");
    assert!(!grey(&mut ui));
}

/// The check of kept lists sees a drawing at an offset as the same
/// picture as the drawing made again at its place, also inside a
/// transform. A kept piece can hold the old drawing of a native widget at
/// an offset while the widget has drawn itself again at its place (it
/// scrolled away for a moment and back; found by the random test, seed
/// 52). A real difference is still found.
#[test]
fn the_check_sees_a_moved_drawing_as_the_same_picture() {
    let rect = |y: f32, color: u32| rf_render::Cmd::Rect { rect: rf_render::Rect::new(4.0, y, 10.0, 5.0), radius: 0.0, fill: rf_render::Fill::Solid(color) };
    let turned = |inner: Vec<rf_render::Cmd>| {
        let mut cmds = vec![rf_render::Cmd::PushTransform { transform: [0.8, 0.0, 0.0, 0.8, 3.0, 2.0], animating: false }];
        cmds.extend(inner);
        cmds.push(rf_render::Cmd::PopTransform);
        DisplayList { cmds }
    };
    let old = std::sync::Arc::new(DisplayList { cmds: vec![rect(16.0, 0xFF20_3040)] });
    let kept = turned(vec![rf_render::Cmd::List { list: old, offset: (0.0, -10.0) }]);
    let new = turned(vec![rect(6.0, 0xFF20_3040)]);
    assert!(kept.flatten() != new.flatten(), "flatten puts the offset in a transform of its own");
    assert_eq!(first_difference(&moved_in(&kept), &moved_in(&new)), None);
    let other = turned(vec![rect(7.0, 0xFF20_3040)]);
    assert_eq!(first_difference(&moved_in(&kept), &moved_in(&other)), Some(1));

    // In a layer a kept picture may be up to a pixel off (seeds 44 and
    // 17: the layer moved, or moves, since it was recorded). Outside one
    // it may not.
    let layer = |y: f32| {
        let mut list = DisplayList::new();
        list.push_layer(rf_render::Layer::new(rf_render::Rect::new(0.0, y, 20.0, 20.0)));
        list.cmds.push(rect(y, 0xFF20_3040));
        list.pop_layer();
        list.cmds.push(rect(y, 0xFF20_3040));
        list
    };
    assert_eq!(first_difference(&layer(6.0), &layer(6.0)), None);
    let (a, mut b) = (layer(6.0), layer(6.6));
    b.cmds[3] = rect(6.0, 0xFF20_3040);
    assert_eq!(first_difference(&a, &b), None);
    assert_eq!(first_difference(&a, &layer(6.6)), Some(3));
    assert_eq!(first_difference(&a, &layer(8.0)), Some(0));
}

/// A node with a z-index moves out of the box whose layer draws it, into
/// another box, and a list is made before the update: the layers are still
/// the ones of the update before. The list draws each lifted node once,
/// and its size stays bounded. (Found by the random test, seed 30: the
/// list grew until the memory ran out.)
#[test]
fn a_list_made_after_a_lifted_node_moved_stays_bounded() {
    let mut ui = ui();
    let node = |ui: &mut Ui, parent: Option<NodeId>, kind: &str, class: &str, style: &str, text: Option<&str>| {
        let n = ui.context_mut().create(kind).unwrap();
        ui.set(n, "class", class).unwrap();
        if !style.is_empty() {
            ui.set_style(n, style).unwrap();
        }
        if let Some(t) = text {
            ui.set(n, "text", t).unwrap();
        }
        if let Some(p) = parent {
            ui.append_child(p, n).unwrap();
        }
        n
    };
    let root = node(&mut ui, None, "box", "sliding moved dim regc tall row", "flex-direction: column; visibility: hidden", None);
    ui.set_root(root).unwrap();
    let t1 = node(&mut ui, Some(root), "text", "big under abs grid", "align-items: center; flex-basis: 40px; flex-grow: 0; flex-shrink: 0; overflow-wrap: normal; text-indent: 15px", Some("ok done"));
    node(&mut ui, Some(t1), "i", "over sliding hide turning dim", "min-height: auto", Some("ete cafe"));
    node(&mut ui, Some(t1), "textarea", "reg soft pulsing dim", "", Some(""));
    let t2 = node(&mut ui, Some(root), "text", "reg brk span", "vertical-align: super", Some(""));
    let b = node(&mut ui, Some(t2), "b", "over", "", Some("two words"));
    let fixed = node(&mut ui, Some(b), "box", "short turning fixed span soft", "", None);
    node(&mut ui, Some(fixed), "box", "cqs", "", None);
    let tagged = node(&mut ui, Some(fixed), "tagged", "stick dim sliding", "column-width: 50px; min-height: auto; width: 30px", None);
    let image = node(&mut ui, Some(tagged), "image", "pulsing small moved", "", None);
    ui.set(image, "src", "one").unwrap();
    let pile = node(&mut ui, Some(tagged), "pile", "grow short tall", "", None);
    node(&mut ui, Some(pile), "blinker", "", "", None);
    let lifted = node(&mut ui, Some(tagged), "box", "grow", "z-index: 2", None);
    let image = node(&mut ui, Some(lifted), "image", "", "", None);
    ui.set(image, "src", "two").unwrap();
    let generated = node(&mut ui, Some(b), "box", "gen sliding rev", "", None);
    let other = node(&mut ui, Some(generated), "box", "grow sliding big", "display: block", None);
    let canvas = node(&mut ui, Some(other), "canvas", "", "", None);
    ui.set(canvas, "src", "two").unwrap();
    let t3 = node(&mut ui, Some(other), "text", "hide", "", Some("render"));
    node(&mut ui, Some(t3), "span", "units", "", Some("render"));
    for t in [0.1, 0.2] {
        ui.set_time(t);
        ui.update(480.0, 600.0);
        ui.display_list();
    }
    ui.insert_child(other, 3, lifted).unwrap();
    let len = ui.display_list().flatten().len();
    assert!(len < 400, "a list of {len} commands for 20 nodes");
    check(&mut ui, "after the move");
}

/// Nodes drawn out of tree order (z-index) move in the tree, and a list is
/// made before the update: the layers are still the ones of the update
/// before, and a node can be below a node of its own layer. The list draws
/// each lifted node once: its size stays bounded. (Found by the random
/// test, seed 30: the list grew until the memory ran out.)
#[test]
fn a_list_made_after_moves_of_lifted_nodes_stays_bounded() {
    let mut r = Rng::new(30);
    let mut ui = ui();
    let root = ui.add(None, "box", "flex-direction: column").unwrap();
    ui.set_root(root).unwrap();
    let mut nodes = vec![root];
    for i in 0..8 {
        let parent = *r.pick(&nodes);
        let n = ui.add(Some(parent), "box", &format!("position: relative; z-index: {}; padding: 2; min-height: 6; background-color: #20{:02x}40", i % 3 - 1, i * 20)).unwrap();
        nodes.push(n);
    }
    for _ in 0..300 {
        ui.update(480.0, 600.0);
        for _ in 0..1 + r.below(3) {
            let (n, to) = (*r.pick(&nodes[1..]), *r.pick(&nodes));
            if n != to && !ui.context().tree().is_ancestor(n, to) {
                let at = r.below(3);
                let _ = ui.insert_child(to, at, n);
            }
        }
        let len = ui.display_list().flatten().len();
        assert!(len < 400, "a list of {len} commands for 9 boxes");
        // (the hit test walks the same layers)
        for (x, y) in [(5.0, 5.0), (12.0, 20.0), (3.0, 40.0)] {
            ui.hit_test(x, y);
        }
    }
}

/// A run of rows moved by an offset (a list that scrolls by whole pixels)
/// draws bit for bit what a new recording draws: boxes on the pixel grid
/// land on the same pixels, and a glyph run keeps its glyph places while
/// only its origin moves (`Cmd::Glyphs`). The rows have heights and
/// paddings in parts of a pixel, so the glyph places are too. The CPU
/// renderer draws the same pixels from both lists.
#[test]
fn runs_moved_by_an_offset_are_exact() {
    let mut ui = Ui::with_threads(1);
    // (a run of three rows is six commands: small pieces too)
    ui.frame.keep_from(2);
    ui.frame.keep_moves(true);
    ui.set_stylesheet("main", ".list { flex-direction: column; overflow: scroll; height: 300 } .row { height: 21.3; flex-shrink: 0; padding-left: 3.7; background-color: #202020 }").unwrap();
    let root = ui.add(None, "box", "flex-direction: column").unwrap();
    ui.set_root(root).unwrap();
    let list = ui.add(Some(root), "box", "").unwrap();
    ui.set(list, "class", "list").unwrap();
    for i in 0..200 {
        let row = ui.add(Some(list), "box", "").unwrap();
        ui.set(row, "class", "row").unwrap();
        ui.add_text(row, &format!("row {i}: a few words, Wq"), "").unwrap();
    }
    fn offsets(list: &DisplayList) -> usize {
        list.cmds.iter().map(|c| if let rf_render::Cmd::List { list, offset } = c { (*offset != (0.0, 0.0)) as usize + offsets(list) } else { 0 }).sum()
    }
    let mut moved = 0;
    // (scale 1, then 2 with steps of half a pixel: whole device pixels)
    let steps = [0.0, 7.0, 47.0, 40.0, 60.0, 61.0, 20.0, 33.0, 34.0, 35.0].map(|at| (at, 1.0)).into_iter().chain([3.0, 40.5, 41.0, 41.5, 80.0, 79.5, 52.5, 52.0, 10.5, 11.0].map(|at| (at, 2.0)));
    for (step, (at, scale)) in steps.enumerate() {
        ui.set_pixel_scale(scale);
        ui.set_scroll_offset(list, 0.0, at);
        ui.update(400.0, 400.0);
        moved += offsets(ui.display_list());
        let kept = ui.display_list().clone();
        let fresh = ui.flat_display_list();
        let (a, b) = (kept.flatten(), fresh.flatten());
        if let Some(i) = a.cmds.iter().zip(&b.cmds).position(|(x, y)| x != y).or((a.len() != b.len()).then_some(0)) {
            panic!("step {step}: command {i} differs:\n{:?}\n{:?}", a.cmds.get(i), b.cmds.get(i));
        }
        let side = (400.0 * scale) as u32;
        let mut renderer = rf_render::FatmapRenderer::new(1);
        let (mut pa, mut pb) = (rf_render::Surface::new(side, side), rf_render::Surface::new(side, side));
        renderer.render(&kept, ui.fonts(), &mut pa, scale, 0xFF00_0000);
        renderer.render(&fresh, ui.fonts(), &mut pb, scale, 0xFF00_0000);
        assert!(pa.pixels().0 == pb.pixels().0, "step {step}: the pixels differ");
    }
    assert!(moved >= 20, "runs used again at an offset: {moved}");
}
