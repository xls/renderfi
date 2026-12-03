//! Gap 590: a node of a web page that starts or stops being the
//! containing block of the absolute and fixed boxes below it. Every
//! property that makes one (`position`, `transform`, `translate`,
//! `rotate`, `scale`, `perspective`, `filter`, `backdrop-filter`,
//! `contain`, `container-type`, `will-change`), set in every way a style
//! can change (a class on the node, `:has()`, sibling rules, an attribute,
//! `:hover`, `:focus-within`, a variable, `@media`), gives the boxes of a
//! full update in the same update.

use crate::incremental_tests::env_number;
use crate::*;
use rf_util::Rng;

/// The page: boxes in boxes, with absolute boxes (in a box, in a text,
/// in an absolute box) and a fixed box at several depths.
const PAGE: &str = r#"<link rel="preset" href="html">
<div id="n0" class="b">
  <div id="n1" class="b">
    <div id="n2" class="b"><span id="a1" class="abs"></span>
      <div id="n3" class="b"><div id="a2" class="fill"><div id="a3" class="abs"></div></div></div>
    </div>
    <div id="n4" class="b"><p id="n5">Some words <span id="a4" class="low"></span> and more</p></div>
  </div>
  <div id="n6" class="b">
    <div id="n7" class="b"><div id="f1" class="fx"></div><input id="in"></div>
    <div id="n8" class="b"><div id="n9" class="b"><div id="f2" class="fx"></div><span id="a5" class="low"></span></div></div>
  </div>
</div>"#;

const BASE: &str = "body { margin: 0; font: 14px/18px sans-serif }
.b { padding: 4px; border: 1px solid #444; min-height: 20px }
.abs { position: absolute; top: 3px; right: 5px; width: 20px; height: 10px; background: #a33 }
.fill { position: absolute; inset: 2px; background: rgb(0 0 0 / 0.2) }
.low { position: absolute; bottom: 2px; left: 4px; width: 8px; height: 8px; background: #3a3 }
.fx { position: fixed; top: 7px; left: 9px; width: 15px; height: 15px; background: #33a }
.v { position: var(--p, static) }
";

const BOXES: &[&str] = &["n0", "n1", "n2", "n3", "n4", "n5", "n6", "n7", "n8", "n9"];
const CLASSES: &[&str] = &["k0", "k1", "k2", "k3", "k4", "k5"];

/// What makes (or, for `static`, unmakes) a containing block.
const DECLS: &[&str] = &[
    "position: relative",
    "position: static",
    "position: sticky",
    "transform: translate(3px, 2px)",
    "transform: none",
    "translate: 2px 1px",
    "rotate: 2deg",
    "scale: 1.05",
    "perspective: 300px",
    "transform-style: preserve-3d",
    "filter: blur(1px)",
    "filter: none",
    "backdrop-filter: blur(2px)",
    "contain: layout",
    "contain: paint",
    "contain: strict",
    "contain: content",
    "contain: none",
    "container-type: inline-size",
    "container-type: size",
    "will-change: transform",
    "will-change: filter",
    "will-change: opacity",
    "will-change: rotate",
    "--p: relative",
    "--p: static",
];

fn sheet(r: &mut Rng) -> String {
    let mut css = String::from(BASE);
    let c = |r: &mut Rng| format!(".{}", r.pick(CLASSES));
    for _ in 0..24 {
        let decl = r.pick(DECLS);
        let sel = match r.below(12) {
            0 | 1 => c(r),
            2 => format!("{}:has({})", c(r), c(r)),
            3 => format!("{}:has(> {})", c(r), c(r)),
            4 => format!("{} + {}", c(r), c(r)),
            5 => format!("{} ~ {}", c(r), c(r)),
            6 => format!("{} > {}", c(r), c(r)),
            7 => format!("{}[data-k=x]", c(r)),
            8 => format!("{}:hover", c(r)),
            9 => format!("{}:focus-within", c(r)),
            10 => format!("{}:not({})", c(r), c(r)),
            _ => {
                css.push_str(&format!("@media (min-width: 450px) {{ {} {{ {decl} }} }}\n", c(r)));
                continue;
            }
        };
        css.push_str(&format!("{sel} {{ {decl} }}\n"));
    }
    css
}

fn page(css: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    let markup = format!("{PAGE}<style>{css}</style>");
    let root = ui.load_markup(&markup).unwrap();
    ui.set_root(root).unwrap();
    ui
}

/// One random change, made the same way in every UI; what it was.
fn change(r: &mut Rng, uis: &mut [&mut Ui], size: &mut (f32, f32)) -> String {
    let id = *r.pick(BOXES);
    let mut all = |f: &dyn Fn(&mut Ui)| uis.iter_mut().for_each(|ui| f(ui));
    match r.below(11) {
        0..=4 => {
            let class = *r.pick(CLASSES);
            all(&|ui| drop(ui.toggle_class(ui.find(id).unwrap(), class)));
            format!("toggle {class} on {id}")
        }
        5 => {
            let on = if r.one_in(2) { "x" } else { "" };
            all(&|ui| drop(ui.set(ui.find(id).unwrap(), "data-k", on)));
            format!("data-k={on} on {id}")
        }
        6 => {
            let (x, y) = (r.below(size.0 as usize) as f32, r.below(size.1 as usize) as f32);
            all(&|ui| drop(ui.input(Input::PointerMove { x, y })));
            format!("pointer at {x} {y}")
        }
        7 => {
            let focus = r.one_in(2);
            all(&|ui| ui.focus(focus.then(|| ui.find("in").unwrap())));
            format!("focus {focus}")
        }
        8 => {
            all(&|ui| drop(ui.toggle_class(ui.find(id).unwrap(), "v")));
            format!("toggle v on {id}")
        }
        9 => {
            let style = *r.pick(&["--p: relative", "--p: static", ""]);
            all(&|ui| drop(ui.set_style(ui.find(id).unwrap(), style)));
            format!("style '{style}' on {id}")
        }
        _ => {
            size.0 = if size.0 > 450.0 { 420.0 } else { 480.0 };
            format!("width {}", size.0)
        }
    }
}

/// The styles and boxes of every node are the same in `a` and `b`.
/// (The pictures are not compared: with nested turned clips the display
/// list of a kept layer and of a new one may cull a little differently.)
#[track_caller]
fn same_boxes(a: &Ui, b: &Ui, what: &str) {
    for n in a.context().tree().iter().map(|n| n.id).collect::<Vec<_>>() {
        let (la, lb) = (a.layout(n), b.layout(n));
        let (Some(la), Some(lb)) = (la, lb) else {
            assert_eq!(la.is_some(), lb.is_some(), "{what}: {n:?} has a layout");
            continue;
        };
        assert_eq!(la.style, lb.style, "{what}: {n:?} style");
        assert_eq!((la.rect, la.content), (lb.rect, lb.content), "{what}: {n:?} box");
    }
    assert_eq!(a.dump_tree(), b.dump_tree(), "{what}: dump");
}

/// Random rules and changes: the incremental update gives the styles
/// and boxes of a full one after every change.
#[test]
fn containing_block_changes_match_a_full_update() {
    let mut r = Rng::new(env_number("RF_SEED", 0x590C_B10C_5EED_0001));
    for case in 0..env_number("RF_CASES", 40) {
        let css = sheet(&mut r);
        let (mut inc, mut full) = (page(&css), page(&css));
        let mut size = (420.0, 600.0);
        inc.update(size.0, size.1);
        full.update(size.0, size.1);
        let mut log = Vec::new();
        for round in 0..40 {
            for _ in 0..1 + r.below(3) {
                log.push(change(&mut r, &mut [&mut inc, &mut full], &mut size));
            }
            log.push(format!("update {round}"));
            inc.update(size.0, size.1);
            full.frame.invalidate();
            full.update(size.0, size.1);
            same_boxes(&inc, &full, &format!("case {case}, round {round}\n{css}\n{}", log.join("\n")));
        }
    }
}

fn rect(ui: &Ui, id: &str) -> (f32, f32, f32, f32) {
    let r = ui.layout(ui.find(id).unwrap()).unwrap().rect;
    (r.x, r.y, r.width, r.height)
}

/// Each property, set and taken away by a `:has()` on the box around:
/// the absolute box follows its containing block at once, and the
/// fixed box too (a transform, a filter, `contain` ... hold it; `position`
/// does not).
#[test]
fn each_property_makes_and_unmakes_a_block_through_has() {
    const P: &str = r#"<link rel="preset" href="html">
<div id="outer" style="padding: 20px">
  <div id="mid" style="margin-top: 30px; padding: 5px; height: 100px">
    <div><span id="flag"></span></div>
    <div id="abs" style="position: absolute; top: 1px; left: 2px; width: 10px; height: 10px"></div>
    <div id="fix" style="position: fixed; top: 3px; left: 4px; width: 10px; height: 10px"></div>
  </div>
</div>"#;
    // (the property, does it hold fixed boxes)
    let props: &[(&str, bool)] = &[
        ("position: relative", false),
        ("transform: translate(0)", true),
        ("translate: 0 0", true),
        ("rotate: 0deg", true),
        ("scale: 1", true),
        ("perspective: 200px", true),
        ("filter: blur(0)", true),
        ("backdrop-filter: blur(0)", true),
        ("contain: layout", true),
        ("contain: paint", true),
        ("contain: strict", true),
        ("contain: content", true),
        ("container-type: inline-size", true),
        ("will-change: transform", true),
        ("will-change: filter", true),
    ];
    for &(prop, holds_fixed) in props {
        let mut ui = Ui::with_threads(1);
        let markup = format!("{P}<style>body {{ margin: 0 }} #mid:has(.on) {{ {prop} }}</style>");
        let root = ui.load_markup(&markup).unwrap();
        ui.set_root(root).unwrap();
        ui.update(500.0, 400.0);
        let (outer, fixed) = (rect(&ui, "abs"), rect(&ui, "fix"));
        // (the page is the root: #outer is the window; #mid has no border)
        let o = rect(&ui, "outer");
        assert_eq!((outer.0, outer.1), (o.0 + 2.0, o.1 + 1.0), "{prop}");
        assert_eq!((fixed.0, fixed.1), (4.0, 3.0), "{prop}");
        let flag = ui.find("flag").unwrap();
        for round in 0..2 {
            ui.toggle_class(flag, "on").unwrap();
            ui.update(500.0, 400.0);
            let mid = rect(&ui, "mid");
            assert_eq!((rect(&ui, "abs").0, rect(&ui, "abs").1), (mid.0 + 2.0, mid.1 + 1.0), "{prop}, round {round}: on");
            let want_fix = if holds_fixed { (mid.0 + 4.0, mid.1 + 3.0) } else { (4.0, 3.0) };
            assert_eq!((rect(&ui, "fix").0, rect(&ui, "fix").1), want_fix, "{prop}, round {round}: on, fixed");
            ui.toggle_class(flag, "on").unwrap();
            ui.update(500.0, 400.0);
            assert_eq!(rect(&ui, "abs"), outer, "{prop}, round {round}: off");
            assert_eq!(rect(&ui, "fix"), fixed, "{prop}, round {round}: off, fixed");
        }
    }
}

