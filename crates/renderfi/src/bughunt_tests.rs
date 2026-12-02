//! Bug hunt 2026-11-28: the incremental update against a full one, for
//! what `incremental_tests.rs` leaves out: a clock that moves
//! (transitions and keyframe animations), paint-only styles (transforms,
//! filters, shadows, clips, masks, blend modes, 3D), grid placement, and
//! input (wheel, keys, typed text, presses).
//!
//! Two UIs get the same steps. One updates the normal way. The other
//! starts over before every update (`frame.invalidate()`). Styles, boxes
//! and display lists must be the same.
//!
//! `RF_SEED` and `RF_CASES` make a longer run.

use crate::incremental_tests::{Op, apply, live, new_ui, random_op, sleeps, type_name};
use crate::*;
use rf_util::Rng;

const EXTRA_CSS: &str = "
    @keyframes spin { from { transform: rotate(0deg) } to { transform: rotate(360deg) } }
    @keyframes grow { from { width: 20px; opacity: 0.2 } 50% { height: 60px } to { width: 120px; opacity: 1 } }
    @keyframes tint { from { background-color: #ff0000; color: #00ff00 } to { background-color: #0000ff; color: #ffffff } }
    @keyframes pad { from { padding: 0; margin-left: 0 } to { padding: 12px; margin-left: 30px } }
    .t-layout::first-line { text-decoration: underline; word-spacing: 3px }
    .t-all { transition: all 0.3s }
    .t-size { transition: width 0.2s linear, height 0.4s ease-in 0.1s }
    .t-paint { transition: opacity 0.25s, transform 0.25s, background-color 0.5s, color 0.1s }
    .t-layout { transition: padding 0.2s, margin 0.2s, gap 0.3s, font-size 0.2s, left 0.2s, top 0.2s }
    .a-spin { animation: spin 0.7s linear infinite }
    .a-grow { animation: grow 0.5s ease-out 0.1s 2 alternate both }
    .a-tint { animation: tint 0.3s infinite alternate }
    .a-pad { animation: pad 0.4s 3, tint 0.9s forwards }
    .a-paused { animation: grow 0.5s infinite; animation-play-state: paused }
    .tf { transform: translate(7px, 3px) rotate(8deg) }
    .tf2 { transform: scale(0.8); transform-origin: 0 0 }
    .tf:hover { transform: translate(20px, 0) scale(1.1) }
    .op { opacity: 0.6 }
    .op:hover { opacity: 0.9 }
    .blur { filter: blur(2px) }
    .sh { box-shadow: 0 2px 6px #000000; border-radius: 6px }
    .sh:hover { box-shadow: 0 6px 16px #000000, inset 0 0 3px #ffffff }
    .grad { background-image: linear-gradient(to right, #ff0000, #0000ff); background-size: 50% 100%; background-repeat: no-repeat }
    .clipc { clip-path: circle(40%) }
    .clipi { clip-path: inset(4px round 6px) }
    .mask { mask-image: linear-gradient(#000000, transparent) }
    .blend { mix-blend-mode: multiply; background-color: #808000 }
    .back { backdrop-filter: blur(3px) }
    .p3d { perspective: 300px }
    .r3d { transform: rotateY(30deg); transform-style: preserve-3d }
    .will { will-change: transform }
    .out { outline: 2px dashed #ff00ff; outline-offset: 3px }
    .tsh { text-shadow: 1px 1px 2px #000000 }
    .clamp { line-clamp: 2 }
    .rtl { direction: rtl }
    .snap { overflow: scroll; scroll-snap-type: y mandatory; max-height: 70px }
    .snap > * { scroll-snap-align: start }
    .snap:modal, .snap:popover-open { scrollbar-color: #ff0000 #0000ff; scrollbar-width: thin }
    :indeterminate, :read-write { outline: 1px solid #00ff00 }
    .smooth { overflow: auto; scroll-behavior: smooth; max-height: 50px; max-width: 120px }
    .g2 { display: grid; grid-template-columns: repeat(auto-fill, minmax(40px, 1fr)); grid-auto-rows: 20px; gap: 2px }
    .g3 { display: grid; grid-template-areas: 'a a b' 'c d b'; grid-template-rows: auto 1fr }
    .ga { grid-area: a } .gb { grid-area: b } .gs { grid-column: span 2; grid-row: 2 / 4 }
    .jc { justify-content: space-between; align-content: center; flex-wrap: wrap }
    .bd { border: 3px dotted #00ffff; border-left-width: 9px; border-top-style: double }
    .t-all:hover { width: 77px; padding: 5px; background-color: #445566 }
    .t-size:focus-within { height: 33px }
    .t-paint:active { transform: scale(0.9); opacity: 0.5 }
    .t-all::before { content: 'm'; transition: all 0.2s }
    .t-all:hover::before { margin-left: 10px; color: #ff0000 }
    @container (min-width: 100px) { .t-layout { padding: 8px } .a-grow { animation-duration: 0.2s } }
    @media (min-width: 500px) { .t-size { width: 55px } .tf { transform: none } }
    @layer base { .lb { width: 40px; color: #00ff00 } .lr { padding: 7px } }
    .lr { width: revert-layer; padding: revert-layer }
    .imp { width: 66px !important; opacity: 0.7 !important }
    .all-u { all: unset; display: flex }
    .inh { padding: inherit; width: inherit; color: inherit }
    .cnt { counter-reset: n } .cnt > * { counter-increment: n } .cnt > *::before { content: counter(n) '.' counters(n, '-', lower-roman) }
    .a-grow.t-size, .a-pad.t-layout { transition: width 0.3s, padding 0.2s }
    .sqv { --k: 1 }
    @container style(--k: 1) { .sq { padding-left: 6px; color: #aa0000 } }
    @container style(--k) and (not style(--k: 2)) { .sq { height: 21px } }
    .envp { padding-top: env(safe-area-inset-top); margin-left: max(env(safe-area-inset-left), 2px); height: env(titlebar-area-height, 14px) }
    .lhs { line-height: 2lh; width: calc(3lh + 1rlh) }
";

const EXTRA_CLASSES: &[&str] = &[
    "t-all", "t-size", "t-paint", "t-layout", "a-spin", "a-grow", "a-tint", "a-pad", "a-paused", "tf", "tf2", "op", "blur", "sh", "grad", "clipc", "clipi", "mask", "blend", "back", "p3d", "r3d", "will", "out", "tsh", "clamp", "rtl", "snap", "smooth", "g2", "g3", "ga",
    "gb", "gs", "jc", "bd", "lb", "lr", "imp", "all-u", "inh", "cnt", "sqv", "sq", "envp", "lhs",
];

const EXTRA_PROPS: &[(&str, &[&str])] = &[
    ("transform", &["none", "translate(5px, 9px)", "rotate(15deg)", "scale(1.3)", "scale(0)", "translate(50%, 0) rotate(3deg)", "matrix(1, 0.2, 0, 1, 4, 0)", "rotateX(40deg)", "perspective(200px) rotateY(20deg)"]),
    ("transform-origin", &["center", "0 0", "100% 50%", "10px 20px"]),
    ("translate", &["none", "5px", "10px 20%", "1px 2px 30px"]),
    ("rotate", &["none", "15deg", "x 40deg", "1 1 0 60deg", "calc(asin(1) / 3)"]),
    ("scale", &["none", "1.3", "1 2", "50%", "0"]),
    ("isolation", &["auto", "isolate"]),
    ("object-fit", &["fill", "contain", "cover", "none", "scale-down"]),
    ("object-position", &["center", "left top", "20% 10px"]),
    ("image-rendering", &["auto", "pixelated"]),
    ("opacity", &["1", "0.5", "0", "0.99", "calc(cos(60deg))"]),
    ("filter", &["none", "blur(1px)", "brightness(1.2)", "drop-shadow(1px 1px 2px #000000)", "grayscale(1) blur(2px)"]),
    ("backdrop-filter", &["none", "blur(2px)"]),
    ("box-shadow", &["none", "0 1px 3px #000000", "inset 0 0 4px #ff0000", "2px 2px 0 1px #00ff00, 0 0 9px #0000ff", "0 0 4px light-dark(#ff0000, #0000ff)"]),
    ("background-color", &["transparent", "light-dark(#ffffff, #000000)", "rgb(from currentcolor r g b / 25%)", "color(display-p3 1 0 0)"]),
    ("color-scheme", &["normal", "light", "dark", "light dark"]),
    ("border-radius", &["0", "4", "50%", "2px 8px"]),
    ("background-image", &["none", "linear-gradient(#ff0000, #00ff00)", "radial-gradient(circle, #ffffff, #000000)", "conic-gradient(#ff0000, #0000ff)", "repeating-linear-gradient(45deg, #000000 0, #ffffff 6px)"]),
    ("background-size", &["auto", "cover", "10px 10px", "50%"]),
    ("clip-path", &["none", "circle(30%)", "inset(3px)", "polygon(50% 0, 100% 100%, 0 100%)", "ellipse(40% 20%)"]),
    ("mask-image", &["none", "linear-gradient(to right, #000000, transparent)"]),
    ("mix-blend-mode", &["normal", "multiply", "screen", "difference"]),
    ("perspective", &["none", "150px", "600px"]),
    ("transform-style", &["flat", "preserve-3d"]),
    ("backface-visibility", &["visible", "hidden"]),
    ("will-change", &["auto", "transform", "opacity"]),
    ("outline", &["none", "1px solid #ff0000", "3px dotted #00ff00"]),
    ("outline-offset", &["0", "4", "-2"]),
    ("text-shadow", &["none", "1px 1px #000000", "0 0 3px #ff0000"]),
    ("line-clamp", &["none", "1", "3"]),
    ("direction", &["ltr", "rtl"]),
    ("transition", &["none", "all 0.2s", "width 0.3s linear", "opacity 0.1s, transform 0.4s ease-in-out 0.05s", "height 0.2s steps(3)", "layout 0.2s", "all 0.15s allow-discrete"]),
    ("animation", &["none", "spin 0.5s infinite", "grow 0.3s", "tint 0.2s 2 alternate", "pad 0.4s both", "grow 0.5s -0.2s infinite reverse", "spin 1s steps(4) infinite"]),
    ("animation-play-state", &["running", "paused"]),
    ("grid-template-columns", &["none", "1fr 1fr", "repeat(3, 30px)", "repeat(auto-fill, 50px)", "minmax(20px, 1fr) auto", "[a] 40px [b] 1fr"]),
    ("grid-template-rows", &["none", "20px auto", "repeat(2, 1fr)"]),
    ("grid-auto-flow", &["row", "column", "row-dense"]),
    ("grid-column", &["auto", "1", "2 / 4", "span 2", "-1", "1 / -1"]),
    ("grid-row", &["auto", "2", "span 2", "1 / 3"]),
    ("justify-content", &["flex-start", "center", "space-between", "space-evenly", "flex-end"]),
    ("align-content", &["stretch", "center", "space-around"]),
    ("justify-items", &["stretch", "center", "flex-end"]),
    ("justify-self", &["auto", "center", "flex-end"]),
    ("border-style", &["solid", "dashed", "double", "none"]),
    ("border-width", &["0", "1", "5"]),
    ("border-left-width", &["0", "4px"]),
    ("scroll-snap-type", &["none", "y mandatory", "x proximity"]),
    ("scroll-snap-align", &["none", "start", "center"]),
    ("scroll-behavior", &["auto", "smooth"]),
    ("overscroll-behavior", &["auto", "contain"]),
    ("overscroll-behavior-y", &["auto", "none"]),
    ("scroll-snap-stop", &["normal", "always"]),
    ("scroll-margin", &["0", "10px", "4px 8px"]),
    ("scroll-padding-top", &["0", "12px"]),
    ("scroll-padding-inline", &["0", "6px 2px"]),
    ("scrollbar-width", &["auto", "thin", "none"]),
    ("scrollbar-color", &["auto", "#ff0000 #00ff00", "currentcolor transparent"]),
    ("user-select", &["auto", "none", "text"]),
    ("text-wrap", &["wrap", "balance", "nowrap"]),
    ("hyphens", &["manual", "auto"]),
    ("word-spacing", &["0", "3px"]),
    ("text-underline-offset", &["auto", "4px", "-30%"]),
    ("text-underline-position", &["auto", "under"]),
    ("text-decoration-skip-ink", &["auto", "none", "all"]),
    ("fill", &["red", "none", "currentColor", "url(#g) blue", ""]),
    ("stroke-width", &["0", "2px", "50%", "1em"]),
    ("stroke-dasharray", &["none", "4 2", "1,2,3"]),
    ("transform-box", &["content-box", "fill-box", "view-box"]),
    ("tab-size", &["8", "2", "30px"]),
    ("font-variant-caps", &["normal", "small-caps", "all-small-caps", "unicase"]),
    ("font-kerning", &["auto", "none"]),
    ("font-stretch", &["normal", "condensed", "150%"]),
    ("background-color", &["#00000000", "#336699", "#ff000080"]),
    ("width", &["auto", "44", "130", "round(30%, 7px)", "hypot(30px, 40px)", "10dvw"]),
    ("height", &["auto", "25", "80", "mod(77px, 25px)", "env(safe-area-inset-bottom, 9px)", "2lh"]),
    ("--k", &["1", "2", "0"]),
    ("padding", &["0", "6"]),
    ("left", &["auto", "15"]),
    ("all", &["unset", "initial", "revert"]),
    ("width", &["inherit", "50px !important", "revert-layer"]),
    ("counter-reset", &["none", "n", "n 3", "reversed(n)"]),
    ("counter-increment", &["none", "n", "n 2"]),
    ("counter-set", &["none", "n 7"]),
];

/// A step of a run.
#[derive(Clone, Debug)]
enum Step {
    Op(Op),
    Time(f64),
    In(Input),
    Update,
}

fn extra_ui() -> Ui {
    let mut ui = new_ui();
    ui.set_stylesheet("extra", EXTRA_CSS).unwrap();
    ui
}

/// What a text layout shows (see `incremental_tests::text_shape`).
fn text_shape(t: &rf_text::TextLayout) -> impl PartialEq + std::fmt::Debug + use<> {
    let glyphs: Vec<_> = t.glyphs.iter().map(|g| (g.font, g.glyph, g.x.to_bits(), g.y.to_bits(), g.size.to_bits(), g.cluster)).collect();
    (glyphs, t.lines.clone(), t.inlines.clone(), t.pieces.clone(), t.width.to_bits(), t.height.to_bits())
}

/// Two printed commands are the same but for numbers that differ by less
/// than a thousandth (see `incremental_tests::nearly`).
fn nearly(a: &str, b: &str) -> bool {
    let number = |c: char| c.is_ascii_digit() || matches!(c, '.' | '-' | 'e');
    let (mut a, mut b) = (a, b);
    loop {
        let (i, j) = (a.find(number).unwrap_or(a.len()), b.find(number).unwrap_or(b.len()));
        if a[..i] != b[..j] {
            return false;
        }
        (a, b) = (&a[i..], &b[j..]);
        if a.is_empty() || b.is_empty() {
            return a.is_empty() && b.is_empty();
        }
        let (i, j) = (a.find(|c| !number(c)).unwrap_or(a.len()), b.find(|c| !number(c)).unwrap_or(b.len()));
        let close = match (a[..i].parse::<f64>(), b[..j].parse::<f64>()) {
            (Ok(x), Ok(y)) => (x - y).abs() < 1e-3,
            _ => a[..i] == b[..j],
        };
        if !close {
            return false;
        }
        (a, b) = (&a[i..], &b[j..]);
    }
}

/// The printed form of a command without the ids of its paths and
/// images (the program counts them: tests that run at the same time take
/// numbers in between).
fn without_path_ids(text: &str) -> String {
    let mut text = text.to_string();
    for mark in ["Path { id: ", "Image { id: "] {
        let mut out = String::with_capacity(text.len());
        let mut rest = text.as_str();
        while let Some(at) = rest.find(mark) {
            let after = &rest[at + mark.len()..];
            let digits = after.bytes().take_while(u8::is_ascii_digit).count();
            out.push_str(&rest[..at + mark.len()]);
            out.push('_');
            rest = &after[digits..];
        }
        out.push_str(rest);
        text = out;
    }
    text
}

fn picture(ui: &mut Ui) -> rf_render::DisplayList {
    let mut list = ui.display_list().flatten();
    for c in &mut list.cmds {
        if let rf_render::Cmd::PushLayer(layer) = c {
            layer.cache = None;
        }
    }
    crate::incremental_tests::glyphs_placed(&mut list);
    list
}

/// The same checks as `incremental_tests::assert_same`.
#[track_caller]
fn assert_same(a: &mut Ui, b: &mut Ui, what: &str) {
    for n in a.context().tree().iter().map(|n| n.id).collect::<Vec<_>>() {
        let (la, lb) = (a.layout(n), b.layout(n));
        let path: Vec<String> = std::iter::successors(Some(n), |&n| a.context().node(n)?.parent).map(|n| type_name(a, n)).collect();
        let name = format!("{what}: {} {n:?}", path.join(" in "));
        let (Some(la), Some(lb)) = (la, lb) else {
            assert_eq!(la.is_some(), lb.is_some(), "{name}: has a layout");
            continue;
        };
        assert_eq!((la.cursor, la.ignores_pointer, la.placeholder, la.is_span), (lb.cursor, lb.ignores_pointer, lb.placeholder, lb.is_span), "{name}: flags");
        assert_eq!((la.inert, la.modal), (lb.inert, lb.modal), "{name}: inert, modal");
        // (a moving node that cannot be seen sleeps: it and the nodes
        // below it keep the values of the last time it was styled; the
        // full update styles them for now, and may find nothing moving)
        if sleeps(a, n) {
            continue;
        }
        assert_eq!(la.style, lb.style, "{name}: style");
        assert_eq!(la.rect, lb.rect, "{name}: rect");
        assert_eq!(la.content, lb.content, "{name}: content box");
        assert_eq!(crate::incremental_tests::scroll_size(la), crate::incremental_tests::scroll_size(lb), "{name}: content size");
        assert_eq!(la.spans(), lb.spans(), "{name}: spans");
        assert_eq!(la.decorations, lb.decorations, "{name}: text decorations");
        assert_eq!(la.first(), lb.first(), "{name}: first line and letter");
        assert_eq!(la.text.as_deref().map(text_shape), lb.text.as_deref().map(text_shape), "{name}: text");
    }
    // (the boxes of nodes asleep are in the dump)
    if !a.context().tree().iter().any(|n| a.frame.is_asleep(n.id)) {
        assert_eq!(a.dump_tree(), b.dump_tree(), "{what}: dump");
    }
    assert_eq!(a.is_animating(), b.is_animating(), "{what}: is_animating");
    for n in live(a) {
        assert_eq!(a.scroll_offset(n), b.scroll_offset(n), "{what}: scroll offset of {n:?}");
    }
    assert_eq!((a.focused(), a.hovered()), (b.focused(), b.hovered()), "{what}: focus and hover");
    let (pa, pb) = (picture(a), picture(b));
    let mut depth = 0;
    let same = |x: &rf_render::Cmd, y: &rf_render::Cmd, depth: i32| match (x, y) {
        (rf_render::Cmd::Path { path: p, transform: t, fill: f, stroke: s }, rf_render::Cmd::Path { path: q, transform: u, fill: g, stroke: r }) => (&p.verbs, t, f, s) == (&q.verbs, u, g, r),
        _ => {
            x == y || {
                // (a path inside a mask is a new object in a full update: same shape, new id)
                let (a, b) = (without_path_ids(&format!("{x:?}")), without_path_ids(&format!("{y:?}")));
                a == b || ((depth > 0 || matches!(x, rf_render::Cmd::PushLayer(_))) && nearly(&a, &b))
            }
        }
    };
    let differ = pa.cmds.iter().zip(&pb.cmds).position(|(x, y)| {
        let ok = same(x, y, depth);
        depth += matches!(x, rf_render::Cmd::PushLayer(_)) as i32 - matches!(x, rf_render::Cmd::PopLayer) as i32;
        !ok
    });
    if let Some(i) = differ.or((pa.len() != pb.len()).then_some(pa.len().min(pb.len()))) {
        panic!("{what}: display lists differ at command {i} of {} and {}:\n{:?}\n{:?}", pa.len(), pb.len(), pa.cmds.get(i), pb.cmds.get(i));
    }
    for (x, y) in [(5.0, 5.0), (40.0, 30.0), (120.0, 60.0), (250.0, 90.0), (60.0, 150.0), (290.0, 190.0)] {
        assert_eq!(a.hit_test(x, y), b.hit_test(x, y), "{what}: hit test at {x} {y}");
    }
}

/// Features a run may use. A failing run with fewer features is easier
/// to read, and one family of bugs does not hide the next.
#[derive(Clone, Copy)]
struct Mix {
    clock: bool,
    input: bool,
    /// Classes and properties with transitions and animations.
    moving: bool,
}

fn random_step(r: &mut Rng, ui: &Ui, size: (f32, f32), now: f64, mix: Mix) -> Option<Step> {
    let nodes = live(ui);
    let n = *r.pick(&nodes);
    let moving = |name: &str| name.starts_with("t-") || name.starts_with("a-") || name == "transition" || name.starts_with("animation");
    Some(match r.below(30) {
        0..=7 => Step::Op(random_op(r, ui, size)?),
        8..=11 => {
            let class = *r.pick(EXTRA_CLASSES);
            if !mix.moving && moving(class) {
                return None;
            }
            Step::Op(Op::Toggle(n, class))
        }
        12..=17 => {
            let (name, values) = *r.pick(EXTRA_PROPS);
            if !mix.moving && moving(name) {
                return None;
            }
            Step::Op(Op::Style(n, format!("{name}: {}", r.pick(values))))
        }
        18..=20 if mix.clock => Step::Time(now + *r.pick(&[0.0, 0.004, 0.016, 0.016, 0.05, 0.1, 0.33, 1.0, 5.0])),
        21..=28 if mix.input => {
            let (x, y) = (r.below(size.0 as usize) as f32, r.below(size.1 as usize) as f32);
            let mods = Modifiers { shift: r.one_in(5), ctrl: r.one_in(6), ..Default::default() };
            Step::In(match r.below(16) {
                0 | 1 => Input::Wheel { dx: 0.0, dy: *r.pick(&[30.0, -30.0, 120.0, 7.0]) },
                2 => Input::Scroll { dx: *r.pick(&[0.0, 12.0]), dy: *r.pick(&[9.0, -40.0]), source: *r.pick(&[ScrollSource::Wheel, ScrollSource::Touchpad]) },
                3 | 4 => Input::PointerDown { x, y, button: PointerButton::Primary, mods },
                5 | 6 => Input::PointerUp { x, y, button: PointerButton::Primary },
                7 => Input::PointerMove { x, y },
                8 | 9 => Input::Text(r.pick(&["a", "hello world ", "\u{e9}", "\u{5d0}\u{5d1}", "\n"]).to_string()),
                10 => Input::PointerCancel,
                11 => Input::ImePreedit(r.pick(&["", "ka", "\u{304b}"]).to_string()),
                _ => Input::Key { key: r.pick(&[Key::Tab, Key::Backspace, Key::Left, Key::Right, Key::Home, Key::End, Key::Enter, Key::Down, Key::PageDown, Key::Char('a'), Key::Char(' '), Key::Delete, Key::Escape]).clone(), pressed: true, mods },
            })
        }
        // new env() values
        29 => Step::Op(Op::Env(*r.pick(&[0.0, 10.0, 33.5]), *r.pick(&[None, Some(20.0)]))),
        _ => return None,
    })
}

type Ids = std::collections::HashMap<NodeId, NodeId>;

/// Make one step in a UI. `full`: this UI starts over before an update.
fn make(step: &Step, ui: &mut Ui, size: &mut (f32, f32), ids: Option<&mut Ids>, full: bool) -> Option<NodeId> {
    match step {
        Step::Op(op) => return apply(op, ui, size, ids),
        Step::Time(t) => ui.set_time(*t),
        Step::In(e) => drop(ui.input(e.clone())),
        Step::Update => {
            if full {
                ui.frame.invalidate();
            }
            ui.update(size.0, size.1);
        }
    }
    None
}

fn panic_message(e: Box<dyn std::any::Any + Send>) -> String {
    e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default()
}

/// Make `steps` in two new UIs. Gives the first difference (or panic).
fn replay(steps: &[Step]) -> Option<String> {
    let run = || {
        let (mut inc, mut full) = (extra_ui(), extra_ui());
        let root = inc.context().root().unwrap();
        let (mut a, mut b) = (Ids::from([(root, root)]), Ids::from([(root, root)]));
        let mut size = (480.0, 600.0);
        for (i, step) in steps.iter().enumerate() {
            let start = size;
            make(step, &mut inc, &mut size, Some(&mut a), false);
            size = start;
            make(step, &mut full, &mut size, Some(&mut b), true);
            if matches!(step, Step::Update) {
                assert_same(&mut inc, &mut full, &format!("step {i}"));
            }
        }
    };
    std::panic::catch_unwind(run).err().map(panic_message)
}

/// The first line of a failure, without the step number: two runs fail
/// the same way when these agree.
fn kind_of(message: &str) -> String {
    let line = message.lines().next().unwrap_or_default();
    let line = line.replace("assertion `left == right` failed: ", "");
    let line = line.split_once(": ").map_or(line.as_str(), |x| x.1);
    // "input in box NodeId(7): content size" is the kind "input: content size"
    let what = line.rsplit(": ").next().unwrap_or_default();
    let node = line.split(" NodeId").next().unwrap_or(line).split(' ').next().unwrap_or_default();
    let kind = if line.contains(" NodeId") { format!("{node}: {what}") } else { line.to_string() };
    kind.chars().filter(|c| !c.is_ascii_digit()).take(90).collect()
}

/// The shortest list of steps found that still fails the same way.
fn shrink(mut steps: Vec<Step>, kind: &str) -> Vec<Step> {
    let fails = |s: &[Step]| replay(s).is_some_and(|m| kind_of(&m) == kind);
    let mut chunk = steps.len() / 2;
    while chunk > 0 {
        let mut at = 0;
        let mut less = false;
        while at < steps.len() {
            let mut shorter = steps.clone();
            shorter.drain(at..(at + chunk).min(steps.len()));
            if fails(&shorter) {
                steps = shorter;
                less = true;
            } else {
                at += chunk;
            }
        }
        if !less {
            chunk /= 2;
        }
    }
    steps
}

fn env_number(name: &str, default: u64) -> u64 {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

/// Runs random cases with `mix`. Gives each kind of failure found once,
/// with its shortest run.
fn hunt(seed: u64, cases: u64, mix: Mix) -> Vec<String> {
    let mut r = Rng::new(seed);
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let mut found: Vec<(String, String)> = Vec::new();
    for case in 0..cases {
        let (mut inc, mut full) = (extra_ui(), extra_ui());
        let mut size = (480.0, 600.0);
        let mut now = 0.0;
        let mut steps: Vec<Step> = Vec::new();
        for _round in 0..60 {
            let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                for _ in 0..1 + r.below(4) {
                    let Some(mut step) = random_step(&mut r, &inc, size, now, mix) else { continue };
                    if let Step::Time(t) = step {
                        now = t;
                    }
                    let start = size;
                    let made = make(&step, &mut inc, &mut size, None, false);
                    if let (Some(c), Step::Op(Op::Add { made, .. })) = (made, &mut step) {
                        *made = c;
                    }
                    size = start;
                    make(&step, &mut full, &mut size, None, true);
                    steps.push(step);
                }
                steps.push(Step::Update);
                make(&Step::Update, &mut inc, &mut size, None, false);
                make(&Step::Update, &mut full, &mut size, None, true);
                assert_same(&mut inc, &mut full, "live");
            }))
            .err()
            .map(panic_message);
            if let Some(message) = failed {
                let kind = kind_of(&message);
                if !found.iter().any(|(k, _)| *k == kind) {
                    // the run made again from the start must fail the same way
                    let again = replay(&steps).map(|m| kind_of(&m));
                    let text = if again.as_deref() == Some(kind.as_str()) {
                        let short = shrink(steps.clone(), &kind);
                        format!("case {case}: {}\nshortest run ({} steps):\n{short:#?}\n", replay(&short).unwrap_or_default(), short.len())
                    } else {
                        format!("case {case}: {message}\n(made again from the start it gives: {again:?})\n")
                    };
                    found.push((kind, text));
                }
                break;
            }
        }
        if found.len() >= 6 {
            break;
        }
    }
    std::panic::set_hook(hook);
    found.into_iter().map(|x| x.1).collect()
}

fn report(name: &str, found: Vec<String>) {
    assert!(found.is_empty(), "{name}: {} kinds of difference between the incremental and the full update:\n\n{}", found.len(), found.join("\n----\n"));
}

/// Paint-only styles and grid placement, the clock stands still, no input.
#[test]
#[ignore = "bug: masked text keeps its hinting under a new transform; clip-path hit test panics"]
fn bughunt_paint_styles_match_a_full_update() {
    report("paint styles", hunt(env_number("RF_SEED", 0xB06_0002), env_number("RF_CASES", 40), Mix { clock: false, input: false, moving: false }));
}

/// With input: wheel, keys, typed text, presses.
#[test]
#[ignore = "bug: IME preedit stays at the old caret; and the bugs of the paint test"]
fn bughunt_input_matches_a_full_update() {
    report("input", hunt(env_number("RF_SEED", 0xB06_0003), env_number("RF_CASES", 40), Mix { clock: false, input: true, moving: false }));
}

/// With a clock that moves, transitions and keyframe animations.
#[test]
fn bughunt_moving_styles_match_a_full_update() {
    report("moving styles", hunt(env_number("RF_SEED", 0xB06_0004), env_number("RF_CASES", 40), Mix { clock: true, input: false, moving: true }));
}

/// Everything together.
#[test]
#[ignore = "bug: all of the above together"]
fn bughunt_everything_matches_a_full_update() {
    report("everything", hunt(env_number("RF_SEED", 0xB06_0005), env_number("RF_CASES", 40), Mix { clock: true, input: true, moving: true }));
}

/// The first pixel that differs.
fn pixel_difference(a: &rf_render::Surface, b: &rf_render::Surface) -> Option<(u32, u32, u32, u32)> {
    let ((pa, stride), (pb, _)) = (a.pixels(), b.pixels());
    let at = pa.iter().zip(pb.iter()).position(|(x, y)| x != y)? as u32;
    Some((at % stride, at / stride, pa[at as usize], pb[at as usize]))
}

/// Make `steps` in one UI that draws only what changed into a window that
/// keeps its pixels (`render_changes_into`, what every window does).
/// After each frame the window must show the same pixels as a full
/// drawing of the same UI. Gives the first difference (or panic).
fn replay_pixels(steps: &[Step]) -> Option<String> {
    std::panic::catch_unwind(|| {
        let mut ui = extra_ui();
        let root = ui.context().root().unwrap();
        let mut ids = Ids::from([(root, root)]);
        let mut size = (480.0, 600.0);
        let mut window = rf_render::Surface::new(240, 300);
        let mut damage = Vec::new();
        for (i, step) in steps.iter().enumerate() {
            if matches!(step, Step::Update) {
                ui.render_changes_into(&mut window, 0.5, &mut damage);
                let mut all = rf_render::Surface::new(240, 300);
                ui.render_into(&mut all, 0.5);
                if let Some((x, y, got, want)) = pixel_difference(&window, &all) {
                    panic!("step {i}: pixels differ at {x},{y}: the window shows {got:08x}, a full drawing {want:08x}");
                }
            } else {
                make(step, &mut ui, &mut size, Some(&mut ids), false);
            }
        }
    })
    .err()
    .map(panic_message)
}

fn hunt_pixels(seed: u64, cases: u64, mix: Mix) -> Vec<String> {
    let mut r = Rng::new(seed);
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let mut found: Vec<(String, String)> = Vec::new();
    for case in 0..cases {
        let mut ui = extra_ui();
        let size = (480.0, 600.0);
        let mut now = 0.0;
        let mut steps: Vec<Step> = Vec::new();
        for _round in 0..40 {
            for _ in 0..1 + r.below(3) {
                let Some(mut step) = random_step(&mut r, &ui, size, now, mix) else { continue };
                // (the window has one size: its pixels are kept)
                if matches!(step, Step::Op(Op::Size(..))) {
                    continue;
                }
                if let Step::Time(t) = step {
                    now = t;
                }
                let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| make(&step, &mut ui, &mut (480.0, 600.0), None, false))).unwrap_or(None);
                if let (Some(c), Step::Op(Op::Add { made, .. })) = (made, &mut step) {
                    *made = c;
                }
                steps.push(step);
            }
            steps.push(Step::Update);
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| ui.update(size.0, size.1)));
        }
        if let Some(message) = replay_pixels(&steps) {
            let kind = kind_of(&message);
            if !found.iter().any(|(k, _)| *k == kind) {
                // the shortest run that still fails the same way
                let mut short = steps.clone();
                let mut chunk = short.len() / 2;
                while chunk > 0 {
                    let (mut at, mut less) = (0, false);
                    while at < short.len() {
                        let mut shorter = short.clone();
                        shorter.drain(at..(at + chunk).min(short.len()));
                        if replay_pixels(&shorter).is_some_and(|m| kind_of(&m) == kind) {
                            short = shorter;
                            less = true;
                        } else {
                            at += chunk;
                        }
                    }
                    if !less {
                        chunk /= 2;
                    }
                }
                found.push((kind, format!("case {case}: {}\nshortest run ({} steps):\n{short:#?}\n", replay_pixels(&short).unwrap_or_default(), short.len())));
            }
        }
        if found.len() >= 4 {
            break;
        }
    }
    std::panic::set_hook(hook);
    found.into_iter().map(|x| x.1).collect()
}

/// Drawing only the changes shows the same pixels as drawing everything:
/// static styles and input.
#[test]
fn bughunt_changes_drawn_equal_everything_drawn() {
    report("pixels", hunt_pixels(env_number("RF_SEED", 0xB06_0006), env_number("RF_CASES", 25), Mix { clock: false, input: true, moving: false }));
}

/// The same with a clock that moves, transitions and animations.
#[test]
fn bughunt_changes_drawn_equal_everything_drawn_while_moving() {
    report("pixels, moving", hunt_pixels(env_number("RF_SEED", 0xB06_0007), env_number("RF_CASES", 25), Mix { clock: true, input: true, moving: true }));
}

/// Make `steps` (with the ids of a first run) and fail with the first
/// difference.
fn same_after(steps: &[Step]) {
    if let Some(e) = replay(steps) {
        panic!("{e}");
    }
}

/// A moving node that cannot be seen sleeps and does not keep the UI
/// animating, also when another change (the focus) styles it again.
/// (Found by the random test, case 83 of 3000.)
#[test]
fn a_node_asleep_styled_again_does_not_animate_the_ui() {
    let root = NodeId(4294967297);
    same_after(&[Step::Op(Op::Style(root, "display: none".into())), Step::Op(Op::Toggle(root, "a-tint")), Step::Update, Step::Op(Op::Focus(Some(root))), Step::Update]);
}

/// A moving node that becomes `visibility: hidden` cannot be seen: it goes
/// to sleep at once, and the UI stops animating. (Found by the random
/// test, case 570 of 3000.)
#[test]
fn a_moving_node_hidden_goes_to_sleep() {
    let root = NodeId(4294967297);
    same_after(&[Step::Op(Op::Toggle(root, "a-tint")), Step::Update, Step::Op(Op::Style(root, "visibility: hidden".into())), Step::Update]);
}

/// A node of the first run of a recorded case.
fn n(i: u64) -> NodeId {
    NodeId(4294967296 + i)
}

const FAMILY: &str = "\u{1F468}\u{200d}\u{1F469}\u{200d}\u{1F467} family \u{1F1E9}\u{1F1EA}";

/// Keyframes come first, transitions over them (the CSS cascade): a width
/// that slides to `auto` goes on over a paused animation of the width, the
/// same in an update that starts over. (Random test, case 537 of 3000.)
#[test]
fn a_running_transition_is_shown_over_an_animation() {
    same_after(&[
        Step::Op(Op::Add { parent: n(1), at: 5, kind: "box", class: "under", word: FAMILY, made: n(2) }),
        Step::Op(Op::Add { parent: n(1), at: 1, kind: "textarea", class: "under", word: FAMILY, made: n(3) }),
        Step::Op(Op::Add { parent: n(3), at: 6, kind: "box", class: "big", word: "a", made: n(4) }),
        Step::Op(Op::Style(n(3), "transition: width 0.3s linear".into())),
        Step::Update,
        Step::Op(Op::Style(n(3), "width: auto".into())),
        Step::Update,
        Step::Op(Op::Toggle(n(3), "a-paused")),
        Step::Update,
    ]);
}

/// A field that keyframes set starts no transition when its target
/// changes: before and after the change it shows the animation's value.
/// (Random test, seed 23770.)
#[test]
fn an_animated_field_starts_no_transition() {
    same_after(&[
        Step::Op(Op::Add { parent: n(1), at: 0, kind: "pile", class: "auto", word: "", made: n(3) }),
        Step::Op(Op::Focus(Some(n(3)))),
        Step::Op(Op::Toggle(n(3), "t-size")),
        Step::Time(11.0),
        Step::Op(Op::Style(n(3), "display: none".into())),
        Step::Op(Op::Toggle(n(3), "t-all")),
        Step::Update,
        Step::Op(Op::Toggle(n(3), "a-grow")),
        Step::Op(Op::Focus(Some(n(1)))),
        Step::Update,
        Step::Time(11.33),
        Step::Update,
    ]);
    // and the rule itself: a running animation of `opacity` hides the
    // change of its target from the transitions
    let mut ui = extra_ui();
    let root = ui.context().root().unwrap();
    let b = ui.add(Some(root), "box", "height: 40px; transition: opacity 1s linear; animation: grow 1s infinite; opacity: 1").unwrap();
    ui.update(200.0, 200.0);
    ui.set_style(b, "opacity: 0").unwrap();
    ui.update(200.0, 200.0);
    assert!(!ui.frame.animator.has_track(b), "no transition starts");
}

/// The glyphs of a span with `visibility: hidden` are not drawn (a moving
/// span that cannot be seen sleeps, and its color is not looked at).
/// (Random test, seed 23770.)
#[test]
fn a_hidden_span_draws_no_glyphs() {
    same_after(&[
        Step::Op(Op::Add { parent: n(1), at: 6, kind: "text", class: "units", word: "two words", made: n(2) }),
        Step::Op(Op::Add { parent: n(2), at: 5, kind: "span", class: "ghost", word: "", made: n(4) }),
        Step::Op(Op::Toggle(n(4), "a-pad")),
        Step::Update,
        Step::Time(10.532),
        Step::Update,
    ]);
    let mut ui = extra_ui();
    let root = ui.context().root().unwrap();
    let t = ui.add(Some(root), "text", "").unwrap();
    let s = ui.add(Some(t), "span", "visibility: hidden").unwrap();
    ui.set(s, "text", "hidden").unwrap();
    ui.update(200.0, 100.0);
    assert!(!ui.display_list().flatten().cmds.iter().any(|c| matches!(c, rf_render::Cmd::Glyphs { .. })), "nothing of the span is drawn");
}

/// A text that is not shown keeps the old size of a moving box inside it
/// that sleeps: nothing of it can be seen. (Random test, seed 79203.)
#[test]
fn a_hidden_text_with_a_box_asleep() {
    same_after(&[
        Step::Op(Op::Add { parent: n(1), at: 7, kind: "text", class: "cbox", word: "a", made: n(2) }),
        Step::Op(Op::Add { parent: n(2), at: 5, kind: "meter", class: "theme", word: "a longer line of text that wraps in a narrow box", made: n(3) }),
        Step::Time(2.106),
        Step::Op(Op::Toggle(n(3), "a-grow")),
        Step::Op(Op::Style(n(2), "display: none".into())),
        Step::Update,
        Step::Time(2.254),
        Step::Update,
    ]);
}

/// A node inside a hidden one starts no transition; a node that shows
/// again tells the nodes inside it, which then do not appear when styled
/// next. (Random test, case 1134 of 3000.)
#[test]
fn transitions_start_only_where_nodes_show() {
    same_after(&[
        Step::Op(Op::Add { parent: n(1), at: 2, kind: "box", class: "hide", word: "a", made: n(2) }),
        Step::Op(Op::Toggle(n(2), "t-all")),
        Step::Update,
        Step::Op(Op::Toggle(n(2), "cols")),
        Step::Update,
        Step::Op(Op::Toggle(n(2), "tsh")),
        Step::Update,
    ]);
}

/// An animation keeps its clock when its duration changes (here by a
/// `@container` rule): in CSS an animation is known by its name.
/// (Random test, case 1262 of 3000.)
#[test]
fn an_animation_with_a_new_duration_goes_on() {
    same_after(&[
        Step::Op(Op::Add { parent: n(1), at: 0, kind: "pile", class: "cqs", word: "x y z", made: n(2) }),
        Step::Op(Op::Add { parent: n(2), at: 4, kind: "text", class: "stick", word: "", made: n(3) }),
        Step::Op(Op::Add { parent: n(1), at: 6, kind: "meter", class: "clipped", word: "fi ffl 0123", made: n(6) }),
        Step::Op(Op::Toggle(n(6), "a-grow")),
        Step::Op(Op::Move { n: n(6), to: n(3), at: 0 }),
        Step::Time(11.352),
        Step::Update,
        Step::Op(Op::Toggle(n(3), "cqs")),
        Step::Time(11.468),
        Step::Update,
    ]);
    let mut ui = extra_ui();
    let root = ui.context().root().unwrap();
    let b = ui.add(Some(root), "box", "width: 40px; height: 40px; animation: tint 1s linear infinite").unwrap();
    ui.set_time(0.0);
    ui.update(200.0, 200.0);
    ui.set_time(0.25);
    ui.set_style(b, "animation: tint 2s linear infinite").unwrap();
    ui.update(200.0, 200.0);
    // an eighth of the way from red to blue, not red (a new start)
    let color = ui.layout(b).unwrap().style.paint.background;
    assert!(color != 0xFFFF_0000 && color & 0xFF > 0x10, "{color:08x}");
}

/// A span with `display: none` has no text and no boxes in the text it is
/// in. (Random test, case 2650 of 3000.)
#[test]
fn a_span_not_shown_is_not_in_the_text() {
    same_after(&[
        Step::Op(Op::Add { parent: n(1), at: 6, kind: "text", class: "cqs", word: "two words", made: n(2) }),
        Step::Op(Op::Add { parent: n(2), at: 7, kind: "span", class: "hide", word: "a paragraph of many short words", made: n(3) }),
        Step::Op(Op::Add { parent: n(3), at: 6, kind: "box", class: "theme", word: "", made: n(5) }),
        Step::Op(Op::Style(n(5), "animation: pad 0.4s both".into())),
        Step::Update,
        Step::Time(7.782),
        Step::Update,
    ]);
    let mut ui = extra_ui();
    let root = ui.context().root().unwrap();
    let t = ui.add(Some(root), "text", "").unwrap();
    let a = ui.add(Some(t), "span", "").unwrap();
    ui.set(a, "text", "shown").unwrap();
    let b = ui.add(Some(t), "span", "display: none").unwrap();
    ui.set(b, "text", " not shown").unwrap();
    ui.update(300.0, 100.0);
    // ("shown", not "shown not shown")
    let glyphs = ui.layout(t).unwrap().text.as_ref().unwrap().glyphs.len();
    assert!(glyphs < 10, "{glyphs} glyphs");
}

/// A width that slides to `auto` follows its room: a new window size
/// measures its end again. (Random test, case 1006 of 3000.)
#[test]
fn a_slide_to_auto_follows_the_window() {
    same_after(&[
        Step::Op(Op::Add { parent: n(1), at: 3, kind: "meter", class: "cq", word: "two words", made: n(2) }),
        Step::Op(Op::Add { parent: n(1), at: 5, kind: "textarea", class: "cq", word: "", made: n(7) }),
        Step::Op(Op::Add { parent: n(2), at: 6, kind: "input", class: "big", word: "x y z", made: NodeId(4294967301) }),
        Step::Op(Op::Toggle(n(7), "t-size")),
        Step::Op(Op::Size(800.0, 200.0)),
        Step::Op(Op::Move { n: NodeId(4294967301), to: n(7), at: 0 }),
        Step::Time(4.586),
        Step::Update,
        Step::Op(Op::Size(480.0, 200.0)),
        Step::Update,
        Step::Time(4.602),
        Step::Op(Op::Size(300.0, 200.0)),
        Step::Update,
    ]);
}

/// A span shows where the text it is in shows (it has no box of its own):
/// a moving span in view does not sleep. (Random test, seed 134636.)
#[test]
fn a_moving_span_in_view_is_awake() {
    same_after(&[
        Step::Op(Op::Add { parent: n(1), at: 4, kind: "text", class: "regc", word: "fi ffl 0123", made: n(2) }),
        Step::Op(Op::Add { parent: n(2), at: 1, kind: "i", class: "base", word: "x y z", made: n(3) }),
        Step::Update,
        Step::Op(Op::Style(n(3), "animation: pad 0.4s both".into())),
        Step::Update,
    ]);
    let mut ui = extra_ui();
    let root = ui.context().root().unwrap();
    let t = ui.add(Some(root), "text", "").unwrap();
    let s = ui.add(Some(t), "span", "animation: tint 1s infinite").unwrap();
    ui.set(s, "text", "tinted").unwrap();
    ui.set_time(0.0);
    ui.update(200.0, 100.0);
    ui.set_time(0.5);
    ui.update(200.0, 100.0);
    assert!(!ui.frame.is_asleep(s) && ui.is_animating(), "the span's color moves on screen");
}

/// A modal node that takes the focus away shows the styles of the new
/// focus in the same frame: the window that draws only the changes shows
/// what a full drawing shows. (Random test, seed 31689.)
#[test]
fn a_focus_scope_restyles_in_the_same_frame() {
    let steps = [
        Step::Op(Op::Add { parent: n(1), at: 2, kind: "box", class: "under", word: "a longer line of text that wraps in a narrow box", made: n(2) }),
        Step::Update,
        Step::In(Input::PointerDown { x: 436.0, y: 137.0, button: PointerButton::Primary, mods: Modifiers::default() }),
        Step::Op(Op::Style(n(2), "modal: true".into())),
        Step::Update,
    ];
    assert_eq!(replay_pixels(&steps), None);
}

/// A new node, with `made` as its id in the first run.
fn add(parent: NodeId, kind: &'static str, class: &'static str, word: &'static str, made: u64) -> Step {
    Step::Op(Op::Add { parent, at: 9, kind, class, word, made: NodeId(made) })
}

/// A width that slides to `auto` is measured again when its parent gets
/// another width in the slide (here the root, whose size slides after a
/// new window size), not only when its content changes. (Found by the
/// random test with `RF_SEED` 0xB060004, case 6.)
#[test]
fn a_slide_to_auto_follows_a_parent_that_changes() {
    let root = NodeId(4294967297);
    let field = NodeId(4294967298);
    same_after(&[
        add(root, "input", "revwrap", "a longer line of text that wraps in a narrow box", field.0),
        Step::Op(Op::Toggle(field, "t-size")),
        add(field, "box", "pin", "", 4294967299),
        Step::Time(11.7),
        Step::Op(Op::Style(root, "transition: all 0.2s".into())),
        Step::Update,
        Step::Op(Op::Size(300.0, 200.0)),
        Step::Op(Op::Toggle(field, "inh")),
        Step::Update,
        Step::Time(11.752),
        Step::Update,
    ]);
}

/// Text that starts to move in a node with a mask is drawn unhinted: the
/// kept picture of the masked layer is made again. (Found by the random
/// test with `RF_SEED` 0xB060004, case 14.)
#[test]
fn text_that_starts_to_move_in_a_masked_node_drops_its_hinting() {
    let root = NodeId(4294967297);
    let text = NodeId(4294967298);
    same_after(&[
        Step::Op(Op::Style(root, "mask-image: linear-gradient(to right, #000000, transparent)".into())),
        add(root, "text", "block", "a paragraph of many short words", text.0),
        Step::Op(Op::Toggle(text, "t-layout")),
        Step::Op(Op::Toggle(text, "envp")),
        Step::Update,
        Step::Op(Op::Env(33.5, None)),
        Step::Update,
    ]);
}

/// A span with `display: none` adds no text to its text node. Before, it
/// was drawn, and with an animation it showed the colors of the time it
/// went to sleep. (Found by the random test with `RF_SEED=44`, case 15.)
#[test]
fn a_span_with_display_none_shows_no_text() {
    let root = NodeId(4294967297);
    let (text, span) = (NodeId(4294967298), NodeId(4294967299));
    same_after(&[add(root, "text", "cq", "two words", text.0), Step::Update, add(text, "span", "hide", "ok done", span.0), Step::Op(Op::Toggle(span, "a-pad")), Step::Update, Step::Time(2.436), Step::Update]);
    let mut ui = extra_ui();
    let root = ui.context().root().unwrap();
    let text = ui.add_text(root, "", "").unwrap();
    let shown = ui.add(Some(text), "span", "").unwrap();
    ui.set(shown, "text", "seen").unwrap();
    let hidden = ui.add(Some(text), "span", "display: none").unwrap();
    ui.set(hidden, "text", " hidden").unwrap();
    ui.update(480.0, 600.0);
    let glyphs = |ui: &Ui| ui.layout(text).unwrap().text.as_ref().unwrap().glyphs.len();
    let seen = glyphs(&ui);
    ui.set(hidden, "text", " hidden and longer").unwrap();
    ui.update(480.0, 600.0);
    assert_eq!(glyphs(&ui), seen, "only the text of the span that is shown");
    ui.set_style(hidden, "display: inline").unwrap();
    ui.update(480.0, 600.0);
    assert!(glyphs(&ui) > seen + 10, "the span shows again");
}

/// A transition of a typed custom property (`@property --tint`) ends on
/// the value as the cascade writes it (`#204060`), not on the last mixed
/// value (`#204060ff`): a node styled again later reads the same text. A
/// native widget below painted again for the other text. (Found by the
/// random test with `RF_SEED=22`, case 2.)
#[test]
fn a_custom_property_transition_ends_on_the_value_as_written() {
    let root = NodeId(4294967297);
    let (t1, t2) = (NodeId(4294967298), NodeId(4294967299));
    same_after(&[
        Step::Op(Op::Toggle(root, "envp")),
        add(root, "text", "rev", "a longer line of text that wraps in a narrow box", t1.0),
        Step::Op(Op::Style(root, "transition: all 0.2s".into())),
        add(t1, "text", "deco", "two words", t2.0),
        Step::Update,
        Step::Op(Op::Toggle(root, "reg")),
        Step::Op(Op::Style(root, "transform: perspective(200px) rotateY(20deg)".into())),
        add(t2, "meter", "base", "two words", 4294967301),
        Step::Op(Op::Add { parent: t2, at: 0, kind: "box", class: "wide", made: NodeId(4294967303), word: "a paragraph of many short words that goes on and on, long enough to fill a few columns of a box with columns" }),
        Step::Update,
        Step::Time(6.216),
        Step::Update,
        Step::Op(Op::Style(t2, "opacity: 0.5".into())),
        Step::Update,
    ]);
    let mut ui = extra_ui();
    let root = ui.context().root().unwrap();
    ui.set_style(root, "transition: all 0.2s").unwrap();
    ui.update(480.0, 600.0);
    ui.toggle_class(root, "reg").unwrap();
    ui.update(480.0, 600.0);
    ui.set_time(0.1);
    ui.update(480.0, 600.0);
    ui.set_time(1.0);
    ui.update(480.0, 600.0);
    assert_eq!(ui.frame.css_var(root, "--tint"), Some("#204060"));
}

/// A `preserve-3d` node that gets a backdrop filter is flat now: its
/// children are drawn again as flattened. (Found by the random test after
/// the merge of the text group, case 5.)
#[test]
fn children_of_a_3d_node_made_flat_are_drawn_again() {
    let root = NodeId(4294967297);
    let (ghost, over, space, field) = (NodeId(4294967298), NodeId(4294967299), NodeId(4294967300), NodeId(4294967301));
    same_after(&[
        Step::Op(Op::Add { parent: root, at: 1, kind: "box", class: "ghost", word: "", made: ghost }),
        Step::Op(Op::Toggle(root, "tsh")),
        Step::Op(Op::Add { parent: ghost, at: 1, kind: "box", class: "over", word: "", made: over }),
        Step::Op(Op::Add { parent: root, at: 2, kind: "tagged", class: "revwrap", word: "", made: space }),
        Step::Op(Op::Toggle(space, "r3d")),
        Step::Op(Op::Add { parent: space, at: 2, kind: "textarea", class: "cq", word: "two words", made: field }),
        Step::Update,
        Step::Op(Op::Style(field, "transform: perspective(200px) rotateY(20deg)".into())),
        Step::Update,
        Step::Op(Op::Scroll(over, 15.0, 71.0)),
        Step::Update,
        Step::Op(Op::Style(space, "backdrop-filter: blur(2px)".into())),
        Step::Update,
    ]);
}

/// A width that slides to `auto` is measured again when its end style
/// changes in the slide (a new padding). (Found by the random test with
/// `RF_CASES=3000`, case 1048.)
#[test]
fn a_slide_to_auto_follows_a_new_end_style() {
    let root = NodeId(4294967297);
    let (field, text) = (NodeId(4294967298), NodeId(4294967299));
    same_after(&[
        Step::Op(Op::Add { parent: root, at: 5, kind: "input", class: "grow", word: "two words", made: field }),
        Step::Op(Op::Toggle(field, "imp")),
        Step::Op(Op::Toggle(field, "t-all")),
        Step::Op(Op::Style(field, "max-width: min-content".into())),
        Step::Update,
        Step::Op(Op::Add { parent: root, at: 0, kind: "text", class: "regc", word: "render", made: text }),
        Step::Op(Op::Toggle(field, "imp")),
        Step::Time(19.278),
        Step::Update,
        Step::Time(19.328),
        Step::Op(Op::Style(field, "padding: 4".into())),
        Step::Update,
    ]);
}

/// A node with `display: none` whose transform moves cannot be seen: it
/// sleeps, also after every node is styled again. (Found by the random
/// test with `RF_CASES=3000`, case 734.)
#[test]
fn a_spinning_node_with_display_none_sleeps() {
    let root = NodeId(4294967297);
    same_after(&[
        Step::Op(Op::Toggle(root, "hide")),
        Step::Op(Op::Toggle(root, "a-spin")),
        Step::Op(Op::Style(root, "animation-play-state: paused".into())),
        Step::Update,
        Step::Op(Op::Style(root, "animation: spin 0.5s infinite".into())),
        Step::Update,
    ]);
}

/// A node that shows again (`display: none` goes) tells the nodes below
/// it, also those it does not style again: a transition of one of them
/// later starts from what it showed, it does not appear. (Found by the
/// random test with `RF_CASES=3000`, case 118.)
#[test]
fn nodes_below_a_node_that_shows_again_know_it() {
    let root = NodeId(4294967297);
    same_after(&[
        Step::Op(Op::Toggle(root, "hide")),
        Step::Op(Op::Toggle(root, "t-all")),
        Step::Update,
        Step::Op(Op::Toggle(root, "g2")),
        Step::Update,
        Step::Op(Op::Toggle(root, "a-pad")),
        Step::Update,
    ]);
}

/// A sticky node inside a layer (here `mix-blend-mode`) is drawn where
/// it sticks now: the kept picture of the layer is not used when the
/// boxes around it moved. (Found by the random test with `RF_SEED=33`,
/// case 18.)
#[test]
fn a_sticky_node_in_a_layer_follows_a_move() {
    let root = NodeId(4294967297);
    same_after(&[
        Step::Op(Op::Style(root, "height: 20".into())),
        Step::Op(Op::Toggle(root, "revwrap")),
        Step::Op(Op::Toggle(root, "a-pad")),
        Step::Op(Op::Add { parent: root, at: 6, kind: "box", class: "over", word: "render", made: NodeId(4294967298) }),
        Step::Op(Op::Toggle(root, "short")),
        Step::Op(Op::Add { parent: NodeId(4294967298), at: 1, kind: "pile", class: "grid", word: "x", made: NodeId(4294967302) }),
        Step::Op(Op::Add { parent: NodeId(4294967302), at: 2, kind: "pile", class: "stick", word: "x", made: NodeId(4294967303) }),
        Step::Op(Op::Add { parent: root, at: 7, kind: "meter", class: "gen", word: "render", made: NodeId(4294967304) }),
        Step::Op(Op::Style(NodeId(4294967298), "mix-blend-mode: difference".into())),
        Step::Op(Op::Add { parent: NodeId(4294967304), at: 1, kind: "pile", class: "cols", word: "x y z", made: NodeId(4294967308) }),
        Step::Update,
        Step::Op(Op::Destroy(NodeId(4294967308))),
        Step::Update,
    ]);
}

/// A padding that moves in a hidden span moves the text: the span does
/// not sleep, also after its text was placed again (a placed text set
/// `layout_animating` of its spans to false in a full update, not in an
/// incremental one). (Random test with `RF_CASES=3000`, case 1036.)
#[test]
fn a_moving_padding_in_a_hidden_span_does_not_sleep() {
    same_after(&[
        Step::Op(Op::Add { parent: n(1), at: 3, kind: "text", class: "ghost", word: "a paragraph of many short words that goes on and on, long enough to fill a few columns of a box with columns", made: n(2) }),
        Step::Op(Op::Add { parent: n(2), at: 6, kind: "span", class: "gen", word: "e\u{301}te\u{301} cafe\u{301}", made: n(3) }),
        Step::Op(Op::Toggle(n(3), "envp")),
        Step::Op(Op::Toggle(n(3), "t-layout")),
        Step::Op(Op::Toggle(n(3), "sq")),
        Step::Update,
        Step::Op(Op::Style(n(1), "--k: 1".into())),
        Step::Update,
    ]);
}

/// The `perspective` of a node is in the matrices of its children: when
/// it changes, their kept pieces are not used again. (Random test with
/// `RF_CASES=3000`, case 901.)
#[test]
fn a_new_perspective_draws_the_children_again() {
    same_after(&[
        Step::Op(Op::Add { parent: n(1), at: 0, kind: "text", class: "short", word: "x y z", made: n(2) }),
        Step::Op(Op::Toggle(n(2), "bd")),
        Step::Op(Op::Toggle(n(2), "clipi")),
        Step::Op(Op::Add { parent: n(2), at: 6, kind: "box", class: "gen", word: "a longer line of text that wraps in a narrow box", made: NodeId(8589934598) }),
        Step::Op(Op::Toggle(n(2), "r3d")),
        Step::Update,
        Step::Op(Op::Toggle(NodeId(8589934598), "mask")),
        Step::Update,
        Step::Op(Op::Scroll(n(1), 23.0, 5.0)),
        Step::Update,
        Step::Op(Op::Style(n(1), "perspective: 150px".into())),
        Step::Update,
    ]);
}

/// A node that slides to `auto` and is destroyed leaves nothing behind:
/// the next node in its slot does not get its slide. (Random test with
/// `RF_CASES=3000`, case 2588.)
#[test]
fn a_destroyed_node_gives_its_slide_to_nobody() {
    same_after(&[
        Step::Op(Op::Toggle(n(1), "g3")),
        Step::Op(Op::Add { parent: n(1), at: 7, kind: "text", class: "base", word: "a", made: n(2) }),
        Step::Op(Op::Toggle(n(2), "t-size")),
        Step::Update,
        Step::Time(1.4),
        Step::Op(Op::Style(n(2), "height: auto".into())),
        Step::Op(Op::Add { parent: n(1), at: 3, kind: "tagged", class: "clipped", word: FAMILY, made: n(3) }),
        Step::Update,
        Step::Op(Op::Toggle(n(1), "t-all")),
        Step::Op(Op::Destroy(n(2))),
        Step::Update,
        Step::Op(Op::Style(n(3), "width: round(30%, 7px)".into())),
        Step::Time(1.784),
        Step::Update,
    ]);
}

/// A native widget reads the variables: a new variable on it changes the
/// kept picture of a layer above it. (Random test with `RF_CASES=3000`,
/// case 1140.)
#[test]
fn a_new_variable_on_a_widget_in_a_layer_draws_it_again() {
    same_after(&[
        Step::Op(Op::Add { parent: n(1), at: 2, kind: "text", class: "regc", word: "two words", made: n(2) }),
        Step::Op(Op::Add { parent: n(2), at: 7, kind: "text", class: "units", word: FAMILY, made: n(3) }),
        Step::Op(Op::Add { parent: n(3), at: 6, kind: "meter", class: "fit", word: "render", made: n(5) }),
        Step::Update,
        Step::Op(Op::Style(n(3), "transform-style: preserve-3d".into())),
        Step::Op(Op::Style(n(2), "filter: grayscale(1) blur(2px)".into())),
        Step::Update,
        Step::Op(Op::Style(n(5), "--k: 0".into())),
        Step::Update,
    ]);
}

/// A node that glides and gets no place (moved into a field) stops
/// gliding, also in an update that starts over. (Random test with
/// `RF_CASES=3000`, case 2894.)
#[test]
fn a_node_without_a_place_does_not_glide() {
    same_after(&[
        Step::Op(Op::Add { parent: n(1), at: 0, kind: "box", class: "regc", word: "x y z", made: n(2) }),
        Step::Update,
        Step::Op(Op::Style(n(2), "transition: layout 0.2s".into())),
        Step::Op(Op::Style(n(1), "border-left-width: 4px".into())),
        Step::Op(Op::Add { parent: n(1), at: 7, kind: "textarea", class: "revwrap", word: "two words", made: n(6) }),
        Step::Update,
        Step::Op(Op::Move { n: n(2), to: n(6), at: 6 }),
        Step::Update,
    ]);
}

/// The size of a slide to `auto` measured in an update is a new layout
/// style for the node, also when the node was not styled again: a grid
/// around it sizes its tracks with it. (Random test with `RF_CASES=3000`,
/// case 2797.)
#[test]
fn a_measured_slide_is_laid_out_again() {
    same_after(&[
        Step::Op(Op::Add { parent: n(1), at: 2, kind: "tagged", class: "var", word: FAMILY, made: n(2) }),
        Step::Op(Op::Toggle(n(2), "g3")),
        Step::Op(Op::Toggle(n(2), "cbox")),
        Step::Op(Op::Toggle(n(1), "a-grow")),
        Step::Op(Op::Toggle(n(1), "g3")),
        Step::Op(Op::Toggle(n(2), "t-size")),
        Step::Time(6.434),
        Step::Update,
        Step::Op(Op::Style(n(2), "width: inherit".into())),
        Step::Update,
        Step::Time(6.541999999999999),
        Step::Op(Op::Toggle(n(1), "lr")),
        Step::Op(Op::Toggle(n(2), "smooth")),
        Step::Op(Op::Toggle(n(1), "t-all")),
        Step::Update,
        Step::Op(Op::Toggle(n(1), "a-tint")),
        Step::Update,
    ]);
}
