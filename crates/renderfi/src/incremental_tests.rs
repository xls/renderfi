//! The incremental update against a full one. Two UIs get the same random
//! changes. One updates the normal way (only what changed); the other
//! starts over before every update. Their styles, boxes, text and display
//! lists must be the same.
//!
//! "Starts over" is `invalidate`, which keeps what the last frame knows
//! about motion: the transitions, the glides, and the place each anchored
//! node with fallbacks keeps (its last successful position option,
//! anchor_pos.rs). Both UIs keep that place from their own last update, so
//! the same changes give the same place in both.

use crate::native::{Children, Event, Handled, NativeWidget, Painter, Size, WidgetCx};
use crate::*;
use rf_util::Rng;

pub(crate) const CSS: &str = "
    box { padding: 2 }
    text { font-size: 13 }
    .row { flex-direction: row; gap: 3 }
    .col { flex-direction: column; gap: 2 }
    .grid { display: grid; grid-template-columns: 1fr 2fr 60px; gap: 4 }
    .sub { display: grid; grid-template-columns: subgrid [s]; grid-template-rows: subgrid; grid-column: span 2 }
    .subr { display: grid; grid-template-rows: subgrid; grid-row: span 2; column-gap: 7px; padding: 3px 5px }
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
    .units { width: calc(10vw + 2em); min-height: 2rem; max-width: min(100%, 300px); font-size: 1.2em; gap: 0.5em }
    .units text { color: navy; border-color: currentColor; letter-spacing: 0.05em }
    .short { flex: 1 2 30px; margin: 0 auto; padding: 1px 0.5em; gap: 2px 6px; inset: 1px 2px; overflow: hidden visible }
    .short > box { padding-left: 7px; margin-block: 3px; flex-flow: column wrap; place-items: center end; row-gap: 5px }
    .col .short { margin-top: 9px; overflow-y: scroll; font: italic 600 15px/1.4 mono }
    .cols { display: block; columns: 2; column-rule: 2px solid #80c0ff }
    .cols3 { display: block; column-width: 60px; column-count: 3; column-gap: 6px; column-fill: auto; max-height: 90px }
    .cols > .big, .span { column-span: all }
    .pin { position: fixed; right: 8px; bottom: 6px; width: 70px; height: 30px; background-color: #703030 }
    .stick { position: sticky; top: 4px; left: 2px; background-color: #307030 }
    .over { z-index: 3; background-color: #303070 }
    .under { z-index: -1; position: absolute; left: 20px; top: 10px; width: 50px; height: 50px; background-color: #505050 }
    .ghost { visibility: hidden }
    .ghost > text { visibility: visible }
    .auto { overflow: auto; max-height: 60px }
    .clipped { overflow: clip; opacity: 0.8 }
    .row + .col { border-width: 3 }
    .grow ~ box { min-height: 7px }
    .row:hover + box { background-color: #503030 }
    .block::first-line { color: #ffaa00; font-size: 16px; letter-spacing: 1px }
    .col:hover > text::first-letter { font-size: 21px; background-color: #204060 }
    box:nth-child(3n+1) > text { color: #a0ffa0 }
    .col > :nth-last-child(2) { min-width: 21px }
    box:nth-child(2 of .row) { border-radius: 3 }
    box:not(.row, .col) > text:first-child { font-size: 12 }
    :is(.grid, .block) > box { min-height: 9px }
    :where(.big) span:last-of-type { color: #ff8800 }
    .col:has(> .fixed) { background-color: #203020 }
    box:has(text:hover) { border-color: #ff00ff }
    .row:has(+ .hide) { opacity: 0.9 }
    .grid:has(.var ~ .wide) > box { min-width: 17px }
    box:empty { min-width: 14px }
    text:only-child { letter-spacing: 1 }
    text:first-of-type { text-align: center }
    [class^=gr] { border-radius: 2 }
    [class*=ID i] { max-height: 300px }
    [class~=fixed] > box { min-height: 4px }
    box:focus-within { border-color: #00ffff }
    input:focus-visible { border-width: 2 }
    input:placeholder-shown { min-width: 31px }
    box:enabled:focus { opacity: 0.8 }
    .base { flex-direction: row; align-items: baseline; width: 260px; height: 70px; gap: 3px }
    .base > box { width: 60px; height: 30px; padding-top: 4px }
    .base > text:last-child { align-self: baseline; font-size: 19px; order: -1 }
    .revwrap { flex-flow: row wrap-reverse; width: 150px; align-content: flex-start }
    .revwrap > * { order: 2; min-width: 40px }
    .revwrap > :first-child { order: 3; aspect-ratio: 2 / 1; width: 50px }
    .cbox { box-sizing: content-box; width: 80px; height: 24px; padding: 5px; border-width: 2; flex-basis: 30px }
    .fit { width: fit-content; height: max-content; max-width: 200px }
    .fit > text { width: min-content }
    .col > .fit { width: max-content; flex-basis: min-content }
    .deco { text-decoration: underline dotted #ff8800 2px; text-transform: uppercase; text-indent: 12px }
    .deco span { text-decoration: line-through; vertical-align: super; text-transform: none }
    .deco:hover { text-decoration-color: #00ff88; text-decoration-line: overline underline }
    .dots { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; max-width: 70px; font-variant-numeric: tabular-nums }
    .brk { word-break: break-all; overflow-wrap: normal; white-space: break-spaces; text-indent: 10% }
    .brk > box { vertical-align: sub }
    @layer low, high;
    @layer high { .row { min-height: 3px } .grow { color: #aabbcc } }
    @layer low { .row.col, .grow { min-height: 6px; color: #ccbbaa !important } }
    @supports (display: grid) { .wide { min-height: 4px } }
    @supports (float: left) { .wide { min-height: 40px } }
    .cq { container-type: inline-size; container-name: box }
    .cqs { container: side / size; width: 40% }
    @container (min-width: 150px) { text { letter-spacing: 1px } .row { gap: 9px } }
    @container box (max-width: 100px) { box { padding: 1 } }
    @container side (min-height: 60px) { .col { flex-direction: row } }
    .inh > box { width: inherit; color: inherit; padding-left: inherit; cursor: inherit }
    .inh text { font-size: initial; color: unset; white-space: inherit }
    .rev { margin: revert; color: revert }
    @property --pad2 { syntax: '<length>'; inherits: false; initial-value: 2px }
    @property --tint { syntax: '<color>'; inherits: true; initial-value: #808080 }
    .reg { --pad2: 7px; --tint: #204060; padding-top: var(--pad2) }
    .regc { padding-bottom: var(--pad2); border-color: var(--tint) }
    .gen::before { content: '<'; color: #ff8800 }
    .gen::after { content: attr(kind) '!'; font-size: 0.8em }
    .row:hover::after { content: 'h'; color: #00ff00 }
    text.gen::before { content: '*' }
    .gen:empty::before { content: 'e' }
    .big > .gen::after { content: none }
    .gen + .gen::before { content: '+' }
    @counter-style tick { system: cyclic; symbols: '*' '+'; suffix: '' }
    .theme { quotes: '<' '>' '(' ')' }
    .col { counter-reset: item }
    .over::before { content: open-quote counter(item, tick) }
    .ghost::after { content: close-quote }
    .anc { anchor-name: --a }
    .anc2 { anchor-name: --b, --c; anchor-scope: --c }
    .tip { position: absolute; position-anchor: --a; top: anchor(bottom); left: anchor(center, 4px); width: 30px; height: 12px; position-try-fallbacks: flip-block, --side }
    .pop { position: fixed; position-anchor: --b; position-area: bottom span-right; position-visibility: anchors-visible no-overflow; justify-self: anchor-center }
    .sz { position: absolute; position-anchor: --a; width: anchor-size(width); min-height: anchor-size(--b height, 5px); top: calc(anchor(top) - 10px); left: anchor(--c right, 0px); margin-left: anchor-size(height) }
    @position-try --side { top: anchor(top); left: anchor(right); margin: 0 4px }
";

pub(crate) const CLASSES: &[&str] = &["gen", "row", "col", "grid", "sub", "subr", "block", "fixed", "grow", "wide", "abs", "hide", "big", "theme", "var", "em", "units", "short", "pin", "stick", "over", "under", "ghost", "auto", "clipped", "base", "revwrap", "cbox", "fit", "cols", "cols3", "span", "deco", "dots", "brk", "cq", "cqs", "inh", "rev", "reg", "regc", "anc", "anc2", "tip", "pop", "sz"];
// with emoji (a colour glyph, a family joined into one cluster, a flag) and a combining mark
const WORDS: &[&str] = &["", "a", "render", "two words", "a longer line of text that wraps in a narrow box", "a paragraph of many short words that goes on and on, long enough to fill a few columns of a box with columns", "x y z", "fi ffl 0123", "ok \u{1F600} done", "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467} family \u{1F1E9}\u{1F1EA}", "e\u{301}te\u{301} cafe\u{301}"];
const PROPS: &[(&str, &[&str])] = &[
    ("container-type", &["normal", "inline-size", "size"]),
    ("contain", &["none", "size", "inline-size", "layout", "paint", "strict", "content", "layout paint"]),
    ("pointer-events", &["auto", "none"]),
    ("width", &["auto", "calc-size(auto, size)", "calc-size(40px, size + 10px)", "30", "120", "50%", "8em", "20vw", "min(50%, 12em)", "min-content", "max-content", "fit-content", "round(40%, 9px)", "10dvw", "calc(sin(30deg) * 80px)", "3lh"]),
    ("height", &["auto", "20", "75", "3rem", "clamp(20px, 10vh, 5em)", "max-content", "mod(77px, 25px)", "2rlh", "calc(env(safe-area-inset-top) + 9px)"]),
    ("align-items", &["stretch", "baseline", "center", "flex-start"]),
    ("align-self", &["auto", "baseline", "flex-end"]),
    ("flex-wrap", &["nowrap", "wrap", "wrap-reverse"]),
    ("order", &["0", "1", "-2"]),
    ("aspect-ratio", &["auto", "2", "3 / 4"]),
    ("box-sizing", &["border-box", "content-box"]),
    ("flex-basis", &["auto", "40px", "max-content"]),
    ("min-width", &["auto", "40", "min-content", "max-content"]),
    ("max-width", &["auto", "90", "fit-content", "min-content"]),
    ("min-height", &["auto", "max-content"]),
    ("max-height", &["auto", "50", "min-content"]),
    ("margin", &["0", "3", "5 1 0 8", "0 auto", "1em 2%"]),
    ("padding", &["0", "4", "2px 1em"]),
    ("margin-left", &["0", "auto", "6px"]),
    ("padding-top", &["0", "5px", "10%"]),
    ("flex", &["1", "none", "0 0 40px"]),
    ("gap", &["0", "3", "2px 8px"]),
    ("inset", &["auto", "4px 8px"]),
    ("overflow-x", &["visible", "hidden", "clip"]),
    ("overflow-y", &["visible", "auto", "clip"]),
    ("overflow-clip-margin", &["0px", "6px", "border-box 3px"]),
    ("field-sizing", &["fixed", "content"]),
    ("box-decoration-break", &["slice", "clone"]),
    ("column-count", &["auto", "2", "4"]),
    ("column-width", &["auto", "50px", "8em"]),
    ("column-span", &["none", "all"]),
    ("break-inside", &["auto", "avoid"]),
    ("column-fill", &["balance", "auto"]),
    ("column-rule", &["none", "1px solid red", "thick dotted"]),
    ("columns", &["auto", "3", "40px 2"]),
    ("flex-grow", &["0", "1"]),
    ("flex-shrink", &["1", "0"]),
    ("left", &["auto", "5", "40"]),
    ("top", &["auto", "9"]),
    ("position", &["relative", "absolute", "fixed", "sticky"]),
    ("z-index", &["auto", "0", "2", "-1"]),
    ("visibility", &["visible", "hidden", "collapse"]),
    ("bottom", &["auto", "3"]),
    ("display", &["flex", "block", "none", "grid", "contents", "flow-root", "list-item", "contents-box", "inline flex"]),
    ("list-style", &["disc", "none", "lower-roman inside", "'- '"]),
    ("grid-template-columns", &["none", "subgrid", "subgrid [a] [b]", "30px 1fr"]),
    ("grid-template-rows", &["none", "subgrid", "auto 20px"]),
    ("grid-column", &["auto", "span 2", "1 / 3", "a / span 2"]),
    ("writing-mode", &["horizontal-tb", "horizontal-tb", "vertical-rl", "vertical-lr", "sideways-rl", "sideways-lr"]),
    ("direction", &["ltr", "rtl"]),
    ("inline-size", &["auto", "60px", "40%"]),
    ("block-size", &["auto", "30px"]),
    ("max-inline-size", &["none", "80px"]),
    ("min-block-size", &["auto", "20px"]),
    ("margin-block", &["0", "4px 1px", "auto"]),
    ("margin-inline-start", &["0", "7px", "auto"]),
    ("padding-block-start", &["0", "3px"]),
    ("padding-inline", &["0", "2px 6px"]),
    ("inset-block-start", &["auto", "6px"]),
    ("inset-inline-end", &["auto", "2px"]),
    ("border-block", &["none", "2px solid red"]),
    ("border-inline-start", &["none", "3px solid"]),
    ("border-start-end-radius", &["0", "4px"]),
    ("display", &["flex", "block", "none", "grid", "contents"]),
    ("overflow", &["visible", "hidden", "scroll", "auto", "clip"]),
    ("color", &["#ff0000", "#00ff00", "#8080ff", "light-dark(#ff0000, #0000ff)", "rgb(from currentcolor r g b / 50%)", "lab(50 20 20)"]),
    ("color-scheme", &["normal", "light", "dark", "light dark"]),
    ("accent-color", &["auto", "#ff0000"]),
    ("background-color", &["#202020", "#404060"]),
    ("font-size", &["11", "16", "1.5em", "90%", "1.1rem"]),
    ("font-family", &["sans", "mono", "\"Noto Serif\", serif", "monospace", "no-such-font, sans-serif"]),
    ("font-style", &["normal", "italic", "oblique"]),
    ("font-weight", &["normal", "bold"]),
    ("letter-spacing", &["0", "1.5", "-0.5"]),
    ("white-space", &["normal", "nowrap", "pre-wrap", "break-spaces"]),
    ("white-space-collapse", &["collapse", "preserve", "break-spaces"]),
    ("text-wrap-mode", &["wrap", "nowrap"]),
    ("text-wrap-style", &["auto", "balance", "pretty"]),
    ("text-wrap", &["wrap", "nowrap", "balance", "pretty"]),
    ("text-align-last", &["auto", "center", "justify", "end"]),
    ("hyphens", &["manual", "auto", "none"]),
    ("hyphenate-character", &["auto", "'='", "'--'"]),
    ("line-break", &["auto", "strict", "anywhere"]),
    ("text-box", &["normal", "trim-both cap alphabetic", "trim-start", "trim-end ex alphabetic"]),
    ("text-decoration", &["none", "underline", "line-through overline double", "underline wavy red 3px"]),
    ("text-decoration-color", &["currentcolor", "#3366ff", "light-dark(#3366ff, #ff6633)"]),
    ("text-overflow", &["clip", "ellipsis"]),
    ("text-transform", &["none", "uppercase", "capitalize", "lowercase"]),
    ("word-break", &["normal", "break-all", "keep-all"]),
    ("overflow-wrap", &["break-word", "normal", "anywhere"]),
    ("text-indent", &["0", "15px", "20%", "1em"]),
    ("vertical-align", &["baseline", "middle", "sub", "super", "text-top", "text-bottom", "4px", "-20%"]),
    ("font-variant-numeric", &["normal", "tabular-nums"]),
    ("text-underline-offset", &["auto", "3px", "20%"]),
    ("tab-size", &["8", "3", "25px"]),
    ("font-variant-caps", &["normal", "small-caps", "all-small-caps"]),
    ("font-variant-numeric", &["normal", "oldstyle-nums slashed-zero", "diagonal-fractions"]),
    ("font-variant-position", &["normal", "super", "sub"]),
    ("font-variant", &["normal", "jis83 historical-forms", "ordinal"]),
    ("font-feature-settings", &["normal", "\"onum\"", "\"aalt\" 2, \"liga\" 0"]),
    ("font-synthesis", &["weight style small-caps", "none", "style"]),
    ("font-optical-sizing", &["auto", "none"]),
    ("font-kerning", &["auto", "none"]),
    ("font-stretch", &["normal", "condensed"]),
    ("text-align", &["start", "center", "end"]),
    ("opacity", &["1", "0.5"]),
    ("vertical-align", &["baseline", "middle", "top"]),
    ("kind", &["", "note"]),
    ("len", &["1", "4", "9"]),
    ("inert", &["true", "false"]),
    ("anchor-name", &["none", "--a", "--b"]),
    ("position-anchor", &["auto", "--a", "--b", "none"]),
    ("position-area", &["none", "top", "left span-bottom", "center"]),
    ("position-try-fallbacks", &["none", "flip-inline", "flip-start, --side"]),
    ("anchor-scope", &["none", "all"]),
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

/// The content size of a node as a scroll size: at least its padding
/// box. Inside the padding box the content size may differ between an
/// update and a full one: a transform that changed inside the parent's
/// padding box does not lay out the parent again (gap 531), and there it
/// changes no scroll size.
pub(crate) fn scroll_size(l: &crate::frame::NodeLayout) -> (f32, f32) {
    let b = l.style.layout.border;
    (l.content_size.0.max(l.rect.width - b.left - b.right), l.content_size.1.max(l.rect.height - b.top - b.bottom))
}

pub(crate) fn new_ui() -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    let len = PropDesc { flags: rf_core::flags::LAYOUT | rf_core::flags::PAINT, ..native::prop("len", Kind::Float, 3.0) };
    ui.register_native("meter", "box", vec![len], &[], |_| Box::new(Meter)).unwrap();
    ui.register_native("pile", "box", Vec::new(), &[], |_| Box::new(Pile)).unwrap();
    ui.context_mut().add_type("tagged", "box", "", &[], vec![native::prop("kind", Kind::String, "")]).unwrap();
    // A font family list is a name the UI gives a number when it first
    // styles a node with it. Two UIs that style nodes in another order
    // would give other numbers: name the lists the tests use here.
    for family in ["\"Noto Serif\", serif", "monospace", "no-such-font, sans-serif"] {
        ui.context().intern(family);
    }
    ui.set_stylesheet("main", CSS).unwrap();
    let root = ui.add(None, "box", "flex-direction: column").unwrap();
    ui.set_root(root).unwrap();
    ui
}

/// Nodes under the root, parents first.
pub(crate) fn live(ui: &Ui) -> Vec<NodeId> {
    let mut out = vec![ui.context().root().unwrap()];
    let mut i = 0;
    while i < out.len() {
        // (the nodes of ::before and ::after are the engine's: the test leaves them alone)
        out.extend(ui.context().node(out[i]).unwrap().children.iter().copied().filter(|&c| !ui.is_generated(c)));
        i += 1;
    }
    out
}

pub(crate) fn type_name(ui: &Ui, node: NodeId) -> String {
    let n = ui.context().node(node).unwrap();
    ui.context().atom_name(ui.context().registry().get(n.ty).unwrap().name).unwrap().to_string()
}

/// One change to a UI. The random tests pick one with [`random_op`] and
/// make it in every UI; the shrinker keeps a list of them and makes them
/// again without some.
#[derive(Clone, Debug)]
pub(crate) enum Op {
    Scroll(NodeId, f32, f32),
    Focus(Option<NodeId>),
    /// A new node `made` (its id in the first run) under `parent`.
    Add { parent: NodeId, at: usize, kind: &'static str, class: &'static str, word: &'static str, made: NodeId },
    Toggle(NodeId, &'static str),
    Style(NodeId, String),
    Text(NodeId, &'static str),
    Destroy(NodeId),
    Move { n: NodeId, to: NodeId, at: usize },
    Size(f32, f32),
    Pointer(f32, f32),
    Leave,
    /// The app's color scheme: dark or light (`light-dark()` reads it).
    Scheme(bool),
    /// New `env()` values: every safe area inset, and the title bar area
    /// (`Some`: its height).
    Env(f32, Option<f32>),
}

/// A random change for the tree of `ui`. [`apply`] gives the id of a new
/// node.
pub(crate) fn random_op(r: &mut Rng, ui: &Ui, size: (f32, f32)) -> Option<Op> {
    let nodes = live(ui);
    let n = *r.pick(&nodes);
    let ty = type_name(ui, n);
    let to = *r.pick(&nodes);
    let can_move = n != nodes[0] && !ui.context().tree().is_ancestor(n, to);
    Some(match r.below(18) {
        // a scroll offset (sticky nodes follow it)
        17 => Op::Scroll(n, r.below(40) as f32, r.below(80) as f32),
        // the focus
        16 => Op::Focus(if r.below(4) == 0 { None } else { Some(n) }),
        // a new node: what can go where follows the types
        0..=3 => {
            let kinds: &[&str] = match ty.as_str() {
                "text" => &["span", "span", "i", "b", "box", "meter", "text"],
                "span" | "i" | "b" | "input" | "textarea" => &["box"],
                _ => &["box", "box", "tagged", "text", "text", "input", "textarea", "meter", "pile"],
            };
            let (kind, class, word) = (*r.pick(kinds), *r.pick(CLASSES), *r.pick(WORDS));
            Op::Add { parent: n, at: r.below(8), kind, class, word, made: n }
        }
        4 | 5 => Op::Toggle(n, r.pick(CLASSES)),
        6..=8 => {
            let (name, values) = *r.pick(PROPS);
            Op::Style(n, format!("{name}: {}", r.pick(values)))
        }
        9 | 10 => Op::Text(n, r.pick(WORDS)),
        11 if n != nodes[0] => Op::Destroy(n),
        11 => return None,
        12 => {
            let at = r.below(8);
            if !can_move {
                return None;
            }
            Op::Move { n, to, at }
        }
        13 => Op::Size(*r.pick(&[300.0, 480.0, 520.0, 800.0]), *r.pick(&[200.0, 600.0])),
        // the pointer: hover styles
        14 => Op::Pointer(r.below(size.0 as usize) as f32, r.below(size.1 as usize) as f32),
        15 if r.below(3) == 0 => Op::Scheme(r.below(2) == 0),
        _ => Op::Leave,
    })
}

/// Make `op` in `ui`. `ids` maps the ids of the first run to the ids of
/// this one (`None`: the ids are the same). A change to a node this run
/// does not have is left out. Gives the id of a new node.
pub(crate) fn apply(op: &Op, ui: &mut Ui, size: &mut (f32, f32), mut ids: Option<&mut std::collections::HashMap<NodeId, NodeId>>) -> Option<NodeId> {
    let map = |ui: &Ui, ids: &Option<&mut std::collections::HashMap<NodeId, NodeId>>, n: NodeId| match ids {
        None => Some(n),
        Some(m) => m.get(&n).copied().filter(|&n| ui.context().node(n).is_some()),
    };
    let m = |ui: &Ui, n: NodeId| map(ui, &ids, n);
    match op {
        Op::Scroll(n, x, y) => ui.set_scroll_offset(m(ui, *n)?, *x, *y),
        Op::Focus(n) => {
            let to = match n {
                Some(n) => Some(m(ui, *n)?),
                None => None,
            };
            ui.focus(to)
        }
        Op::Add { parent, at, kind, class, word, made } => {
            let parent = m(ui, *parent)?;
            let c = ui.context_mut().create(*kind).unwrap();
            ui.set(c, "class", *class).unwrap();
            if matches!(*kind, "text" | "span" | "i" | "b" | "input" | "textarea") {
                ui.set(c, "text", *word).unwrap();
            }
            // (a shrunk run may put a node where its type may not go)
            if ui.insert_child(parent, *at, c).is_err() {
                ui.destroy(c).unwrap();
                return None;
            }
            if let Some(ids) = ids.as_mut() {
                ids.insert(*made, c);
            }
            return Some(c);
        }
        Op::Toggle(n, class) => drop(ui.toggle_class(m(ui, *n)?, class)),
        // a property the type does not have is an error in every UI alike
        Op::Style(n, decl) => drop(ui.set_style(m(ui, *n)?, decl)),
        Op::Text(n, word) => drop(ui.set(m(ui, *n)?, "text", *word)),
        Op::Destroy(n) => {
            let n = m(ui, *n)?;
            // (with an exit motion where a rule asks for one)
            if Some(n) != ui.context().root() {
                ui.remove(n).unwrap();
            }
        }
        Op::Move { n, to, at } => {
            let (n, to) = (m(ui, *n)?, m(ui, *to)?);
            if Some(n) != ui.context().root() && n != to && !ui.context().tree().is_ancestor(n, to) {
                drop(ui.insert_child(to, *at, n));
            }
        }
        Op::Size(w, h) => *size = (*w, *h),
        Op::Pointer(x, y) => drop(ui.input(Input::PointerMove { x: *x, y: *y })),
        Op::Leave => drop(ui.input(Input::PointerLeave)),
        Op::Scheme(dark) => ui.set_preferred_color_scheme(Some(if *dark { crate::ColorScheme::Dark } else { crate::ColorScheme::Light })),
        Op::Env(inset, bar) => ui.set_css_env(CssEnv { safe_area: [*inset; 4], titlebar_area: bar.map(|h| [10.0, 0.0, 200.0, h]), ..CssEnv::default() }),
    }
    None
}

/// One random change, made the same way in every UI given. Gives the
/// change, with the id of a new node.
pub(crate) fn change(r: &mut Rng, uis: &mut [&mut Ui], size: &mut (f32, f32)) -> Option<Op> {
    let mut op = random_op(r, uis[0], *size)?;
    let start = *size;
    for ui in uis.iter_mut() {
        *size = start;
        if let (Some(c), Op::Add { made, .. }) = (apply(&op, ui, size, None), &mut op) {
            *made = c;
        }
    }
    Some(op)
}

/// What a text layout shows, without the colors (those are read from the
/// styles when painting).
fn text_shape(t: &rf_text::TextLayout) -> impl PartialEq + std::fmt::Debug + use<> {
    let glyphs: Vec<_> = t.glyphs.iter().map(|g| (g.font, g.glyph, g.x.to_bits(), g.y.to_bits(), g.size.to_bits(), g.cluster)).collect();
    (glyphs, t.lines.clone(), t.inlines.clone(), t.pieces.clone(), t.width.to_bits(), t.height.to_bits())
}

/// The two texts are the same but for numbers that differ by less than a
/// thousandth (the printed forms of two commands).
pub(crate) fn nearly(a: &str, b: &str) -> bool {
    nearly_within(a, b, 1e-3)
}

/// The two texts are the same but for numbers that differ by less than
/// `most`.
pub(crate) fn nearly_within(a: &str, b: &str, most: f64) -> bool {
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
            (Ok(x), Ok(y)) => (x - y).abs() < most,
            _ => a[..i] == b[..j],
        };
        if !close {
            return false;
        }
        (a, b) = (&a[i..], &b[j..]);
    }
}

/// The display list with nested lists copied in and without the cache
/// numbers of layers (those count recordings, not what is drawn).
fn picture(ui: &mut Ui) -> rf_render::DisplayList {
    let mut list = ui.display_list().flatten();
    for c in &mut list.cmds {
        if let rf_render::Cmd::PushLayer(layer) = c {
            layer.cache = None;
        }
    }
    glyphs_placed(&mut list);
    list
}

/// Glyph runs with origin (0, 0) and their glyphs at their places. A kept
/// layer picture that moved holds its runs from the old place plus the
/// move: the same places, split otherwise between the origin and the
/// glyphs (`Cmd::Glyphs`). The checks that allow a difference in the last
/// bits compare the places.
pub(crate) fn glyphs_placed(list: &mut rf_render::DisplayList) {
    for c in &mut list.cmds {
        if let rf_render::Cmd::Glyphs { origin, glyphs, .. } = c {
            for g in glyphs.iter_mut() {
                (g.x, g.y) = (origin.0 + g.x, origin.1 + g.y);
            }
            *origin = (0.0, 0.0);
        }
    }
}

/// `node` or a node above it is a moving node that sleeps (it cannot be
/// seen): the values below it are the ones of the last time it was styled.
/// Also a node that is not shown (`display: none` at or above it) with a
/// node asleep in the same hidden subtree: a node asleep whose size moves
/// sleeps only there (`may_sleep`), and the nodes around it are laid out
/// with its old size.
pub(crate) fn sleeps(ui: &Ui, node: NodeId) -> bool {
    let tree = ui.context().tree();
    if std::iter::successors(Some(node), |&n| ui.context().node(n)?.parent).any(|n| ui.frame.is_asleep(n)) {
        return true;
    }
    if !ui.layout(node).is_some_and(|l| l.hidden) {
        return false;
    }
    // the top of the hidden subtree
    let mut top = node;
    while let Some(p) = ui.context().node(top).and_then(|n| n.parent).filter(|&p| ui.layout(p).is_some_and(|l| l.hidden)) {
        top = p;
    }
    tree.iter().any(|n| ui.frame.is_asleep(n.id) && tree.is_ancestor(top, n.id))
}

#[track_caller]
pub(crate) fn assert_same(a: &mut Ui, b: &mut Ui, what: &str) {
    assert_same_with(a, b, what, false);
}

/// [`assert_same`]; `sleepy`: the style of a node that sleeps in `a`
/// (the incremental UI) is not compared, also when it is awake in `b`
/// (for tests whose clock moves: such a node shows the values of the
/// last time it was styled).
#[track_caller]
pub(crate) fn assert_same_with(a: &mut Ui, b: &mut Ui, what: &str, sleepy: bool) {
    for n in a.context().tree().iter().map(|n| n.id).collect::<Vec<_>>() {
        let (la, lb) = (a.layout(n), b.layout(n));
        // the node's type and the types above it, for the message
        let path: Vec<String> = std::iter::successors(Some(n), |&n| a.context().node(n)?.parent).map(|n| type_name(a, n)).collect();
        let name = format!("{what}: {} {n:?}", path.join(" in "));
        let (Some(la), Some(lb)) = (la, lb) else {
            assert_eq!(la.is_some(), lb.is_some(), "{name}: has a layout");
            continue;
        };
        assert_eq!((la.cursor, la.ignores_pointer, la.placeholder, la.is_span), (lb.cursor, lb.ignores_pointer, lb.placeholder, lb.is_span), "{name}: flags");
        assert_eq!((la.inert, la.modal), (lb.inert, lb.modal), "{name}: inert, modal");
        assert_eq!(la.clip(), lb.clip(), "{name}: clip from a placing widget");
        // (a moving node that cannot be seen sleeps: it and the nodes
        // below it keep the values of the last time it was styled; the
        // full update styles them for now, and may find nothing moving)
        if sleeps(a, n) || (sleepy && a.frame.is_asleep(n)) {
            continue;
        }
        assert_eq!(la.style, lb.style, "{name}: style");
        assert_eq!(la.rect, lb.rect, "{name}: rect");
        assert_eq!(la.content, lb.content, "{name}: content box");
        assert_eq!(scroll_size(la), scroll_size(lb), "{name}: content size");
        assert_eq!(la.spans(), lb.spans(), "{name}: spans");
        assert_eq!(la.decorations, lb.decorations, "{name}: text decorations");
        assert_eq!(la.first(), lb.first(), "{name}: first line and letter");
        assert_eq!(la.text.as_deref().map(text_shape), lb.text.as_deref().map(text_shape), "{name}: text");
        assert_eq!(la.field.as_ref().map(|f| (f.width, f.height)), lb.field.as_ref().map(|f| (f.width, f.height)), "{name}: field");
    }
    assert_eq!(a.dump_tree(), b.dump_tree(), "{what}: dump");
    assert_eq!(a.frame.modals, b.frame.modals, "{what}: focus scopes");
    let (pa, pb) = (picture(a), picture(b));
    // A kept layer that moved has its commands from the old place plus
    // the move: inside a layer the last bits of a coordinate can differ
    // from a new recording.
    let mut depth = 0;
    // (paths made with a layout, like wavy lines, are new objects in a full update: same shape, new id)
    let same = |x: &rf_render::Cmd, y: &rf_render::Cmd, depth: i32| match (x, y) {
        (rf_render::Cmd::Path { path: p, transform: t, fill: f, stroke: s }, rf_render::Cmd::Path { path: q, transform: u, fill: g, stroke: r }) => (&p.verbs, t, f, s) == (&q.verbs, u, g, r),
        _ => x == y || ((depth > 0 || matches!(x, rf_render::Cmd::PushLayer(_))) && nearly(&format!("{x:?}"), &format!("{y:?}"))),
    };
    let differ = pa.cmds.iter().zip(&pb.cmds).position(|(x, y)| {
        let ok = same(x, y, depth);
        depth += matches!(x, rf_render::Cmd::PushLayer(_)) as i32 - matches!(x, rf_render::Cmd::PopLayer) as i32;
        !ok
    });
    if let Some(i) = differ.or((pa.len() != pb.len()).then_some(pa.len().min(pb.len()))) {
        panic!("{what}: display lists differ at command {i} of {} and {}:\n{:?}\n{:?}", pa.len(), pb.len(), pa.cmds.get(i), pb.cmds.get(i));
    }
    // what is on top where (z-index, fixed and sticky nodes change it)
    for (x, y) in [(5.0, 5.0), (40.0, 30.0), (120.0, 60.0), (250.0, 90.0), (60.0, 150.0), (290.0, 190.0)] {
        assert_eq!(a.hit_test(x, y), b.hit_test(x, y), "{what}: hit test at {x} {y}");
    }
    crate::kept_tests::ink_check(a, what);
}

/// A step of a recorded run: a change, or an update of both UIs (and the
/// check that they agree).
#[derive(Clone, Debug)]
enum Step {
    Op(Op),
    Update,
}

/// The message of a panic.
fn panic_message(e: Box<dyn std::any::Any + Send>) -> String {
    e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default()
}

/// Make `steps` again in two new UIs. Gives the first difference found
/// (or the first panic).
fn replay(steps: &[Step]) -> Option<String> {
    let run = || {
        let (mut inc, mut full) = (new_ui(), new_ui());
        let root = inc.context().root().unwrap();
        let (mut a, mut b) = (std::collections::HashMap::from([(root, root)]), std::collections::HashMap::from([(root, root)]));
        let mut size = (480.0, 600.0);
        for (i, step) in steps.iter().enumerate() {
            match step {
                Step::Op(op) => {
                    let start = size;
                    apply(op, &mut inc, &mut size, Some(&mut a));
                    size = start;
                    apply(op, &mut full, &mut size, Some(&mut b));
                }
                Step::Update => {
                    inc.update(size.0, size.1);
                    full.frame.invalidate();
                    full.update(size.0, size.1);
                    assert_same(&mut inc, &mut full, &format!("step {i}"));
                }
            }
        }
    };
    std::panic::catch_unwind(run).err().map(panic_message)
}

/// The shortest list of steps found that still fails, by leaving out
/// pieces of `steps` while the run still fails.
fn shrink(mut steps: Vec<Step>) -> Vec<Step> {
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let mut chunk = steps.len() / 2;
    while chunk > 0 {
        let mut at = 0;
        let mut less = false;
        while at < steps.len() {
            let mut shorter = steps.clone();
            shorter.drain(at..(at + chunk).min(steps.len()));
            if replay(&shorter).is_some() {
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
    std::panic::set_hook(hook);
    steps
}

/// A number from the environment, for long runs of the random tests:
/// `RF_SEED`, `RF_CASES`.
pub(crate) fn env_number(name: &str, default: u64) -> u64 {
    rf_util::env::number(name).unwrap_or(default)
}

/// A node that becomes a `@container` is the nearest container of the
/// nodes inside from then on. They must be styled again against it, even
/// when no selector sees the change (here a class only the container
/// rule reads), and even when its first state is the same as for an
/// unknown size. (Found by the random test: a meter inside a text.)
#[test]
fn a_new_container_styles_the_nodes_inside_again() {
    let css = ".outer { container-type: inline-size; width: 200px } .inner { container-type: inline-size; width: 60px }
        .meter-gap { gap: 3px } @container (min-width: 150px) { .meter-gap { gap: 9px } }";
    let gap = |ui: &Ui, n: NodeId| ui.layout(n).unwrap().style.layout.gap.width;
    for parent in ["text", "box"] {
        let mut ui = Ui::with_threads(1);
        ui.register_native("meter", "box", Vec::new(), &[], |_| Box::new(Meter)).unwrap();
        ui.set_stylesheet("main", css).unwrap();
        let root = ui.add(None, "box", "flex-direction: column").unwrap();
        ui.set_root(root).unwrap();
        let outer = ui.add(Some(root), "box", "").unwrap();
        ui.set(outer, "class", "outer").unwrap();
        let mid = ui.add(Some(outer), parent, "").unwrap();
        let meter = ui.add(Some(mid), "meter", "").unwrap();
        ui.set(meter, "class", "meter-gap").unwrap();
        ui.update(480.0, 600.0);
        assert_eq!(gap(&ui, meter), 9.0, "{parent}: inside the 200px container");
        // the node between becomes a container 60px wide
        ui.set(mid, "class", "inner").unwrap();
        ui.update(480.0, 600.0);
        assert_eq!(gap(&ui, meter), 3.0, "{parent}: inside the 60px container");
        ui.frame.invalidate();
        ui.update(480.0, 600.0);
        assert_eq!(gap(&ui, meter), 3.0, "{parent}: after a full update");
    }
}

/// A span that gets its first child makes its text node a text with
/// boxes inside: the text is laid out again with the box, though no rule
/// sees the change and the text node itself did not change. (Found by the
/// random test when `:has()` rules stopped restyling every node above a
/// changed child list.)
#[test]
fn a_box_in_a_span_reaches_its_text() {
    let make = || {
        let mut ui = Ui::with_threads(1);
        ui.set_time(0.0);
        let root = ui.add(None, "box", "flex-direction: column").unwrap();
        ui.set_root(root).unwrap();
        let text = ui.add_text(root, "some words ", "").unwrap();
        let span = ui.context_mut().create("i").unwrap();
        ui.set(span, "text", "in a span").unwrap();
        ui.append_child(text, span).unwrap();
        ui.update(480.0, 600.0);
        (ui, span)
    };
    let ((mut inc, span), (mut full, _)) = (make(), make());
    for ui in [&mut inc, &mut full] {
        let b = ui.add(Some(span), "box", "width: 30; height: 10").unwrap();
        ui.update(480.0, 600.0);
        ui.destroy(b).unwrap();
        let b = ui.add(Some(span), "box", "width: 20; height: 10").unwrap();
        let _ = b;
    }
    inc.update(480.0, 600.0);
    full.frame.invalidate();
    full.update(480.0, 600.0);
    assert_same(&mut inc, &mut full, "a box in a span");
    for ui in [&mut inc, &mut full] {
        let b = ui.context().node(span).unwrap().children[0];
        ui.destroy(b).unwrap();
    }
    inc.update(480.0, 600.0);
    full.frame.invalidate();
    full.update(480.0, 600.0);
    assert_same(&mut inc, &mut full, "no box in the span any more");
}

#[test]
fn random_changes_match_a_full_update() {
    let mut r = Rng::new(env_number("RF_SEED", 0x9E37_79B9_7F4A_7C15));
    let cases = env_number("RF_CASES", 150);
    let mut relayouts = 0;
    let mut generated = 0;
    for case in 0..cases {
        let (mut inc, mut full) = (new_ui(), new_ui());
        let mut size = (480.0, 600.0);
        let mut steps = Vec::new();
        for round in 0..80 {
            let what = format!("case {case}, round {round}");
            let step = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                for _ in 0..1 + r.below(if round < 10 { 6 } else { 3 }) {
                    steps.extend(change(&mut r, &mut [&mut inc, &mut full], &mut size).map(Step::Op));
                }
                steps.push(Step::Update);
                relayouts += inc.update(size.0, size.1).relayout as u32;
                full.frame.invalidate();
                full.update(size.0, size.1);
                assert_same(&mut inc, &mut full, &what);
            }));
            if step.is_err() {
                // the shortest run that fails, to debug it
                let steps = shrink(std::mem::take(&mut steps));
                panic!("{what} fails; the shortest run found:\n{steps:#?}\n{}", replay(&steps).unwrap_or_default());
            }
            generated += inc.context().tree().iter().filter(|n| inc.is_generated(n.id)).count();
        }
    }
    if cases >= 150 {
        assert!(relayouts > 5000, "the changes must lay out often ({relayouts})");
        assert!(generated > 5000, "::before and ::after nodes must be there often ({generated})");
    }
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
    let compound = |r: &mut Rng| match r.below(15) {
        0 => format!("#{}", r.pick(SEL_IDS)),
        1 => format!("[kind={}]", r.pick(&["a", "b"])),
        2 => r.pick(&["[kind]", "[kind^=a]", "[class~=k3]", "[kind|=b]"]).to_string(),
        3 => format!("{}:hover", c(r)),
        4 => format!("{}:focus", c(r)),
        5 => format!("{}{}", r.pick(&["box", "text", "tagged"]), c(r)),
        6 => format!("{}{}", c(r), r.pick(&[":checked", ":disabled", ":first-child", ":last-child", ":only-child", ":empty", ":first-of-type", ":focus-within", ":indeterminate", ":modal", ":popover-open", ":read-write", ":optional"])),
        7 => format!("{}:not({})", c(r), c(r)),
        8 => format!(":is({}, #{})", c(r), r.pick(SEL_IDS)),
        // :has() below, among the children, and after the node
        9 => format!("{}:has({}{})", c(r), r.pick(&["", "> ", "+ ", "~ "]), c(r)),
        10 | 13 => format!("{}{}", c(r), r.pick(&[":nth-child(2n+1)", ":nth-child(odd of .k1)", ":nth-last-child(2)", ":nth-of-type(2)", ":last-of-type"])),
        11 => format!(":where({} {})", c(r), c(r)),
        12 => format!("{}:not({} > {})", c(r), c(r), c(r)),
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
        let sel = match r.below(9) {
            0 | 1 => compound(r),
            2 => format!("{} {}", compound(r), compound(r)),
            3 => format!("{} > {}", compound(r), compound(r)),
            4 => format!("{} {} > {}", compound(r), compound(r), compound(r)),
            5 => format!("{} > {} {}", compound(r), compound(r), compound(r)),
            // siblings: right after, anywhere after, and below a sibling
            6 => format!("{} + {}", compound(r), compound(r)),
            7 => format!("{} ~ {}", compound(r), compound(r)),
            _ => format!("{} ~ {} {}", compound(r), compound(r), compound(r)),
        };
        css.push_str(&format!("{sel} {{ {} }}\n", r.pick(&decls)));
    }
    // generated nodes: they count for no position, and attr() reads an attribute
    for _ in 0..4 {
        let (a, b) = (c(r), c(r));
        css.push_str(&format!("{a}::before {{ content: \"x\"; padding: 2 }} {b} > {}::after {{ content: attr(kind) }}\n", c(r)));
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
            let (prop, on) = (*r.pick(&["checked", "disabled", "indeterminate", "modal", "readonly", "top-layer"]), r.one_in(2));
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
    let mut r = Rng::new(env_number("RF_SEED", 0x51EC_7012_A11C_E5ED));
    let (mut matched, mut styled) = (0, 0);
    for case in 0..env_number("RF_CASES", 60) {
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

/// The top layer keeps the order its nodes joined it through a full
/// update (`invalidate`), and nodes that join it in one update are in
/// tree order, however the update styles them. (Found by the random
/// selector test once `top-layer` was in it.)
#[test]
fn the_top_layer_order_holds_through_a_full_update() {
    let build = || {
        let mut ui = Ui::with_threads(1);
        let root = ui.add(None, "box", "flex-direction: column").unwrap();
        ui.set_root(root).unwrap();
        let first = ui.add(Some(root), "box", "").unwrap();
        let deep = ui.add(Some(first), "box", "width: 100px; height: 100px; left: 0; top: 0").unwrap();
        let next = ui.add(Some(root), "box", "width: 100px; height: 100px; left: 0; top: 0").unwrap();
        ui.update(400.0, 300.0);
        (ui, deep, next)
    };
    // `next` joins first, `deep` later: `deep` is on top, also after a full update
    let (mut ui, deep, next) = build();
    ui.set(next, "top-layer", true).unwrap();
    ui.update(400.0, 300.0);
    ui.set(deep, "top-layer", true).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(ui.hit_test(50.0, 50.0), Some(deep));
    ui.frame.invalidate();
    ui.update(400.0, 300.0);
    assert_eq!(ui.hit_test(50.0, 50.0), Some(deep), "the order of joining holds");
    // both join in one update: `next` comes later in tree order and is on
    // top, whether only the changes are styled or everything
    let (mut inc, deep, next) = build();
    let (mut full, ..) = build();
    for ui in [&mut inc, &mut full] {
        ui.set(next, "top-layer", true).unwrap();
        ui.set(deep, "top-layer", true).unwrap();
    }
    inc.update(400.0, 300.0);
    full.frame.invalidate();
    full.update(400.0, 300.0);
    assert_eq!(inc.hit_test(50.0, 50.0), Some(next));
    assert_eq!(full.hit_test(50.0, 50.0), Some(next));
    assert_same(&mut inc, &mut full, "joined together");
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

/// A node of a hand-written run: 1 is the root, the others are names for
/// the nodes the run makes.
fn node(i: u64) -> NodeId {
    NodeId::new(i as u32 - 1, 1)
}

/// A hand-written run of steps must give the same as a full update after
/// each update.
#[track_caller]
fn same_as_full(steps: &[Step]) {
    if let Some(e) = replay(steps) {
        panic!("{e}");
    }
}

/// A new font size on the root is a new `rem`. A node that uses it gets
/// a new style even below a node whose own font size keeps what its
/// children inherit the same.
#[test]
fn a_new_rem_styles_the_nodes_that_use_it() {
    same_as_full(&[
        Step::Op(Op::Add { parent: node(1), at: 0, kind: "pile", class: "auto", word: "", made: node(2) }),
        Step::Op(Op::Add { parent: node(2), at: 0, kind: "tagged", class: "span", word: "", made: node(3) }),
        Step::Op(Op::Style(node(2), "font-size: 16".into())),
        Step::Op(Op::Style(node(3), "font-size: 1.1rem".into())),
        Step::Update,
        Step::Op(Op::Style(node(1), "font-size: 1.1rem".into())),
        Step::Update,
    ]);
}

/// A textarea lays out its text again when `word-break` (or another text
/// value kept in the packed bits) changes, not only for a new font or
/// width.
#[test]
fn a_textarea_follows_a_new_word_break() {
    same_as_full(&[
        Step::Op(Op::Toggle(node(1), "brk")),
        Step::Op(Op::Add { parent: node(1), at: 0, kind: "text", class: "cbox", word: WORDS[5], made: node(2) }),
        Step::Op(Op::Add { parent: node(2), at: 0, kind: "box", class: "over", word: "", made: node(3) }),
        Step::Op(Op::Toggle(node(2), "cq")),
        Step::Op(Op::Add { parent: node(3), at: 0, kind: "textarea", class: "cols", word: WORDS[4], made: node(4) }),
        Step::Update,
        Step::Op(Op::Style(node(4), "word-break: normal".into())),
        Step::Update,
    ]);
}

/// A text broken across columns, then hidden with its box: its pieces
/// go, as a full update never makes them.
#[test]
fn a_hidden_text_is_in_one_piece() {
    same_as_full(&[
        Step::Op(Op::Add { parent: node(1), at: 0, kind: "box", class: "", word: "", made: node(2) }),
        Step::Op(Op::Add { parent: node(2), at: 0, kind: "meter", class: "cols3", word: "", made: node(3) }),
        Step::Op(Op::Add { parent: node(3), at: 0, kind: "text", class: "", word: WORDS[5], made: node(4) }),
        Step::Update,
        Step::Op(Op::Toggle(node(2), "hide")),
        Step::Update,
    ]);
}

/// A hidden node that leaves a widget that places its children loses the
/// clip the widget gave it, also when it becomes a span in a text (a span
/// has no box, and is not placed the way a box is).
#[test]
fn a_hidden_node_leaves_the_clip_of_a_placing_widget() {
    same_as_full(&[
        Step::Op(Op::Add { parent: node(1), at: 0, kind: "text", class: "", word: "fi ffl 0123", made: node(2) }),
        Step::Op(Op::Add { parent: node(1), at: 1, kind: "pile", class: "", word: "", made: node(3) }),
        Step::Op(Op::Add { parent: node(2), at: 0, kind: "b", class: "hide", word: "render", made: node(4) }),
        Step::Op(Op::Move { n: node(4), to: node(3), at: 0 }),
        Step::Update,
        Step::Op(Op::Move { n: node(4), to: node(2), at: 0 }),
        Step::Update,
    ]);
}

/// A focused password field whose text is set from the app: the caret
/// kept from the old text may sit inside a character of the new one.
#[test]
fn a_password_field_gets_a_new_text_while_focused() {
    same_as_full(&[
        Step::Op(Op::Add { parent: node(1), at: 0, kind: "input", class: "", word: "x y z", made: node(2) }),
        Step::Op(Op::Focus(Some(node(2)))),
        Step::Op(Op::Style(node(2), "password: true".into())),
        Step::Op(Op::Text(node(2), WORDS[9])),
        Step::Update,
    ]);
}

/// A text broken across the columns of a box, then moved into another
/// text or a widget that places its children (both with columns in their
/// style): it is in one piece there. Its old pieces
/// could also point past its lines (a panic in `fragmented`).
#[test]
fn a_moved_text_leaves_its_column_pieces() {
    same_as_full(&[
        Step::Op(Op::Add { parent: node(1), at: 0, kind: "text", class: "col", word: WORDS[5], made: node(2) }),
        Step::Op(Op::Add { parent: node(1), at: 1, kind: "text", class: "var", word: "two words", made: node(3) }),
        Step::Op(Op::Toggle(node(1), "cols")),
        Step::Update,
        Step::Op(Op::Move { n: node(2), to: node(3), at: 0 }),
        Step::Op(Op::Toggle(node(3), "cols3")),
        Step::Update,
    ]);
    // the same into a widget that places its children (with columns in
    // its style, which it does not use)
    same_as_full(&[
        Step::Op(Op::Add { parent: node(1), at: 0, kind: "pile", class: "cols3", word: "", made: node(2) }),
        Step::Op(Op::Add { parent: node(2), at: 0, kind: "box", class: "cols", word: "", made: node(3) }),
        Step::Op(Op::Add { parent: node(3), at: 0, kind: "text", class: "wide", word: WORDS[4], made: node(4) }),
        Step::Update,
        Step::Op(Op::Move { n: node(4), to: node(2), at: 4 }),
        Step::Update,
    ]);
}

/// A list whose rows have no set size: the height of a row comes from its
/// label. A new text of the same height ends at its row (the layout
/// checks that the row kept its size); a text that wraps makes the row
/// taller, so the list is laid out too.
#[test]
fn a_new_text_of_the_same_height_ends_at_its_row() {
    let css = ".list { flex-direction: column } .row { flex-direction: row; gap: 4; padding: 2 } .icon { width: 12; height: 12 } .name { flex-grow: 1; min-width: 0 }
        .bar { flex-direction: row; align-items: center } .perf { width: 120; white-space: nowrap; overflow: hidden } .tagline { flex-shrink: 1; min-width: 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis }";
    let build = |checks: bool| {
        let mut ui = Ui::with_threads(1);
        ui.frame.set_layout_checks(checks);
        ui.set_stylesheet("main", css).unwrap();
        let root = ui.add(None, "box", "flex-direction: column").unwrap();
        ui.set_root(root).unwrap();
        let bar = ui.add(Some(root), "box", "").unwrap();
        ui.set(bar, "class", "bar").unwrap();
        let tagline = ui.add_text(bar, "A tagline that is too long for the window it is shown in, so it is cut", "").unwrap();
        ui.set(tagline, "class", "tagline").unwrap();
        let perf = ui.add_text(bar, "60 fps", "").unwrap();
        ui.set(perf, "class", "perf").unwrap();
        let list = ui.add(Some(root), "box", "").unwrap();
        ui.set(list, "class", "list").unwrap();
        let mut names = Vec::new();
        for i in 0..300 {
            let row = ui.add(Some(list), "box", "").unwrap();
            ui.set(row, "class", "row").unwrap();
            let icon = ui.add(Some(row), "box", "").unwrap();
            ui.set(icon, "class", "icon").unwrap();
            let name = ui.add_text(row, &format!("Row {i}"), "").unwrap();
            ui.set(name, "class", "name").unwrap();
            names.push(name);
        }
        ui.update(400.0, 600.0);
        (ui, names, perf, tagline)
    };
    let (mut ui, names, perf, tagline) = build(true);
    let (mut plain, plain_names, plain_perf, _) = build(false);
    let same = |ui: &Ui, plain: &Ui, what: &str| {
        for (a, b) in ui.context().tree().iter().zip(plain.context().tree().iter()) {
            assert_eq!(ui.layout(a.id).map(|l| l.rect), plain.layout(b.id).map(|l| l.rect), "{what}: node {:?}", a.id);
        }
    };

    // a text of the same height: the label and its row, not the list
    for (k, text) in ["Row 150, changed", "Row 150, changed again", "Row"].into_iter().enumerate() {
        ui.set(names[150], "text", text).unwrap();
        plain.set(plain_names[150], "text", text).unwrap();
        let (st, slow) = (ui.update(400.0, 600.0), plain.update(400.0, 600.0));
        assert!(st.relayout);
        assert!(st.laid_out <= 2, "text {k}: {} nodes laid out", st.laid_out);
        assert!(slow.laid_out >= 4, "without checks the list and the root are laid out too: {}", slow.laid_out);
        assert_eq!(ui.frame.last_changed, 0, "no box changes");
        same(&ui, &plain, text);
    }

    // a frame counter of a set width in a bar whose height comes from its
    // texts: the counter alone is laid out, the cut tagline next to it is
    // not looked at
    let cut = ui.layout(tagline).unwrap().text.clone().unwrap();
    for k in 0..5 {
        let text = format!("{} fps", 100 + k * 7);
        ui.set(perf, "text", text.as_str()).unwrap();
        plain.set(plain_perf, "text", text.as_str()).unwrap();
        let (st, slow) = (ui.update(400.0, 600.0), plain.update(400.0, 600.0));
        assert_eq!(st.laid_out, 1, "the counter");
        assert!(slow.laid_out >= 3, "{}", slow.laid_out);
        assert!(Arc::ptr_eq(&cut, ui.layout(tagline).unwrap().text.as_ref().unwrap()), "the tagline keeps its text layout");
        same(&ui, &plain, &text);
    }

    // a text that wraps: its row gets taller, the rows after it move
    let long = "A label so long that it does not fit on one line of a row of this list at all";
    ui.set(names[150], "text", long).unwrap();
    plain.set(plain_names[150], "text", long).unwrap();
    let st = ui.update(400.0, 600.0);
    plain.update(400.0, 600.0);
    assert!(st.laid_out >= 4, "the label, the row, the list and the root: {}", st.laid_out);
    assert!(ui.frame.last_changed > 149, "{} boxes changed", ui.frame.last_changed);
    same(&ui, &plain, "a text that wraps");
}

/// A text in a span with columns, among boxes: the columns break the text
/// into pieces. The span moves into a text node: it is a piece of that
/// text's lines now, and the text in it is whole again. (Found by the
/// random test, case 2456 of 3000.)
#[test]
fn a_text_broken_by_columns_is_whole_in_a_span_in_a_text() {
    const FAMILY: &str = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467} family \u{1F1E9}\u{1F1EA}";
    let n = NodeId;
    let steps = vec![
        Step::Op(Op::Add { parent: n(4294967297), at: 0, kind: "text", class: "reg", word: FAMILY, made: n(4294967298) }),
        Step::Op(Op::Add { parent: n(4294967298), at: 4, kind: "text", class: "reg", word: "a longer line of text that wraps in a narrow box", made: n(4294967301) }),
        Step::Op(Op::Add { parent: n(4294967298), at: 0, kind: "span", class: "fixed", word: FAMILY, made: n(4294967302) }),
        Step::Op(Op::Add { parent: n(4294967298), at: 3, kind: "text", class: "fixed", word: FAMILY, made: n(4294967303) }),
        Step::Op(Op::Toggle(n(4294967302), "cols3")),
        Step::Op(Op::Move { n: n(4294967302), to: n(4294967297), at: 5 }),
        Step::Op(Op::Move { n: n(4294967301), to: n(4294967302), at: 4 }),
        Step::Update,
        Step::Op(Op::Move { n: n(4294967302), to: n(4294967303), at: 0 }),
        Step::Update,
    ];
    if let Some(e) = replay(&steps) {
        panic!("{e}");
    }
}

#[test]
fn an_anchored_node_that_a_widget_places_is_left_to_the_widget() {
    same_as_full(&[
        Step::Op(Op::Add { parent: node(1), at: 3, kind: "text", class: "base", word: "x y z", made: node(2) }),
        Step::Op(Op::Add { parent: node(1), at: 0, kind: "pile", class: "gen", word: "two words", made: node(3) }),
        Step::Op(Op::Add { parent: node(3), at: 2, kind: "pile", class: "sz", word: "family", made: node(4) }),
        Step::Update,
        Step::Op(Op::Toggle(node(2), "rev")),
        Step::Update,
    ]);
}

#[test]
fn an_anchor_inside_a_later_anchored_node_is_not_used() {
    // the box anchors to a text inside the tagged node, which anchors to the box
    same_as_full(&[
        Step::Op(Op::Add { parent: node(1), at: 1, kind: "tagged", class: "ghost", word: "", made: node(2) }),
        Step::Op(Op::Toggle(node(2), "sz")),
        Step::Op(Op::Add { parent: node(2), at: 5, kind: "text", class: "anc2", word: "x y z", made: node(3) }),
        Step::Op(Op::Add { parent: node(1), at: 0, kind: "meter", class: "cq", word: "", made: node(4) }),
        Step::Op(Op::Add { parent: node(4), at: 4, kind: "box", class: "anc", word: "", made: node(5) }),
        Step::Op(Op::Toggle(node(5), "pop")),
        Step::Update,
        Step::Op(Op::Toggle(node(2), "em")),
        Step::Update,
    ]);
}

#[test]
fn an_anchored_box_inside_a_text_is_left_to_the_text() {
    same_as_full(&[
        Step::Op(Op::Add { parent: node(1), at: 2, kind: "box", class: "wide", word: "", made: node(2) }),
        Step::Op(Op::Add { parent: node(2), at: 0, kind: "text", class: "pin", word: "", made: node(3) }),
        Step::Op(Op::Add { parent: node(3), at: 4, kind: "text", class: "cq", word: "", made: node(4) }),
        Step::Op(Op::Add { parent: node(4), at: 1, kind: "meter", class: "tip", word: "", made: node(5) }),
        Step::Update,
        Step::Op(Op::Size(300.0, 200.0)),
        Step::Update,
    ]);
}

#[test]
fn an_anchored_node_adds_nothing_to_the_content_size_of_its_parent() {
    same_as_full(&[
        Step::Op(Op::Add { parent: node(1), at: 5, kind: "box", class: "anc2", word: "", made: node(2) }),
        Step::Op(Op::Add { parent: node(1), at: 4, kind: "pile", class: "revwrap", word: "x y z", made: node(3) }),
        Step::Op(Op::Add { parent: node(2), at: 2, kind: "meter", class: "row", word: "render", made: node(4) }),
        Step::Op(Op::Toggle(node(2), "sz")),
        Step::Op(Op::Toggle(node(2), "cq")),
        Step::Op(Op::Toggle(node(2), "pin")),
        Step::Op(Op::Move { n: node(3), to: node(4), at: 2 }),
        Step::Update,
        Step::Op(Op::Toggle(node(3), "sz")),
        Step::Update,
    ]);
}

/// `:state()`, `:open` and a scope with a lower limit give the same as a
/// full update when they change.
#[test]
fn custom_states_open_and_scope_limits_are_the_same_as_a_full_update() {
    let css = "@scope (.s) to (.stop) { .t { color: #ff0000; padding: 3 } }
               .c:state(big) > .t { font-size: 20 } .c:open .t { margin: 5 }";
    let run = |full: bool| {
        let mut ui = Ui::with_threads(1);
        ui.set_stylesheet("main", css).unwrap();
        let root = ui.load_markup(r#"<box class="s"><box id="c" class="c"><text id="t1" class="t">a</text><box id="m"><text id="t2" class="t">b</text></box></box></box>"#).unwrap();
        ui.set_root(root).unwrap();
        ui.update(300.0, 200.0);
        let c = ui.find("c").unwrap();
        ui.set_custom_state(c, "big", true).unwrap();
        ui.set(c, "expanded", "true").unwrap();
        ui.add_class(ui.find("m").unwrap(), "stop").unwrap();
        if full {
            ui.frame.invalidate();
        }
        ui.update(300.0, 200.0);
        ["t1", "t2"].map(|id| {
            let l = ui.layout(ui.find(id).unwrap()).unwrap();
            (l.style.text.color, l.rect.x, l.rect.y, l.rect.height)
        })
    };
    let (inc, full) = (run(false), run(true));
    assert_eq!(inc, full);
    assert_eq!(inc[0].0, 0xFFFF_0000);
    assert_ne!(inc[1].0, 0xFFFF_0000, "under the limit");
}

/// A box with many children is laid out again: asking whether the box is
/// a piece of text (once per child that is placed) does not look at all
/// its children. The work grows with the children, not with their square.
#[test]
fn placing_the_rows_of_a_box_does_not_walk_the_box_per_row() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", ".list { flex-direction: column; width: 100% } .row { height: 4; width: 100% }").unwrap();
    let root = ui.add(None, "box", "class: list").unwrap();
    ui.set_root(root).unwrap();
    for _ in 0..600 {
        ui.add(Some(root), "box", "class: row").unwrap();
    }
    ui.update(400.0, 300.0);
    let before = crate::frame::span_kids_seen();
    let stats = ui.update(380.0, 300.0);
    assert!(stats.laid_out >= 600, "every row has a new width: {} laid out", stats.laid_out);
    let seen = crate::frame::span_kids_seen() - before;
    assert!(seen < 600 * 4, "{seen} children looked at to place 600 rows");
}
