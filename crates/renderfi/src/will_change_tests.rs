//! `will-change` is a hint: it keeps a node's picture as a layer, and it
//! never changes what is drawn. Each case is drawn with and without it.

use crate::*;

fn picture(src: &str, w: u32, h: u32) -> Surface {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(src).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(w as f32, h as f32);
    let warnings = ui.take_warnings();
    assert!(warnings.is_empty(), "{warnings:?}");
    ui.render(w, h, 1.0)
}

/// The number of pixels that differ.
fn differ(a: &Surface, b: &Surface) -> usize {
    let mut n = 0;
    for y in 0..a.height() {
        for x in 0..a.width() {
            n += (a.pixel(x, y) != b.pixel(x, y)) as usize;
        }
    }
    n
}

/// A page with `HINT` in the rules of its boxes: drawn with each
/// `will-change` value, it is drawn as without one.
fn same_with_hints(page: &str, w: u32, h: u32) {
    let without = picture(&page.replace("HINT", ""), w, h);
    for hint in ["will-change: transform", "will-change: opacity", "will-change: filter", "will-change: contents", "will-change: transform, opacity"] {
        let with = picture(&page.replace("HINT", hint), w, h);
        assert_eq!(differ(&with, &without), 0, "{hint}");
    }
}

/// Plain 2D transforms with var(), and a transition on them.
#[test]
fn will_change_keeps_2d_transforms() {
    same_with_hints(
        r#"<link rel="preset" href="html"><body style="margin: 0; background: #111">
          <style>
            .a { position: absolute; top: 20px; left: 20px; width: 30px; height: 30px; background: #c33; transform: scale(var(--s)); HINT }
            .b { position: absolute; top: 60px; left: 100px; width: 40px; height: 20px; background: #3a3; transform: translateX(30px) rotate(20deg); transition: transform 200ms; HINT }
            .c { position: absolute; top: 100px; left: 20px; width: 40px; height: 20px; background: #39c; opacity: .5; HINT }
          </style>
          <div class="a" style="--s: 1.5"></div><div class="b"></div><div class="c"></div>
        </body>"#,
        240,
        160,
    );
}

/// The book shelf of litty's Play page (see `span_paint_tests`) with
/// `will-change` and a transition on the books, as the web app writes
/// them: the books keep their 3D transforms and their spines.
#[test]
fn will_change_keeps_a_3d_shelf() {
    same_with_hints(
        r#"<link rel="preset" href="html">
<body style="background: #111; margin: 0; padding: 10px; font: 700 12px sans-serif">
  <style>
    .stage { position: relative; width: 392px; height: 240px; overflow: hidden; perspective: 1600px; perspective-origin: 50% 45%; background: #223 }
    .book { position: absolute; top: 10px; left: 50%; width: 120px; height: 200px; margin-left: -60px; transform-style: preserve-3d; transition: transform 300ms; HINT;
      transform: translateX(calc(120px * var(--cover) + 8px * var(--gaps) + 32px * var(--spines))) translateZ(calc(-60px * var(--back) - 6px * var(--depth))) rotateY(calc(90deg * var(--turn))) scale(var(--scale)) }
    .face, .spine { position: absolute; top: 0; height: 100%; overflow: hidden; backface-visibility: hidden }
    .face { left: 0; width: 100%; transform: translateZ(16px); background: #c33 }
    .spine { left: calc(50% - 16px); width: 32px; background: #3a3 }
    .spine--l { transform: rotateY(-90deg) translateZ(60px); background: #39c }
    .spine--r { transform: rotateY(90deg) translateZ(60px); background: #cc3 }
  </style>
  <div class="stage">
    <div class="book" style="--cover: -0.5; --gaps: -2; --spines: -1.45; --back: 1; --depth: 2; --turn: -1; --scale: 0.9; z-index: 3"><div class="face">A</div><span class="spine spine--l">l</span><span class="spine spine--r">r</span></div>
    <div class="book" style="--cover: -0.5; --gaps: -1; --spines: -0.5; --back: 1; --depth: 1; --turn: -1; --scale: 1; z-index: 4"><div class="face">B</div><span class="spine spine--l">l</span><span class="spine spine--r">r</span></div>
    <div class="book" style="--cover: 0; --gaps: 0; --spines: 0; --back: 0; --depth: 0; --turn: 0; --scale: 1; z-index: 5"><div class="face">C</div><span class="spine spine--l">l</span><span class="spine spine--r">r</span></div>
    <div class="book" style="--cover: 0.5; --gaps: 1; --spines: 0.5; --back: 1; --depth: 1; --turn: 1; --scale: 1; z-index: 4"><div class="face">D</div><span class="spine spine--l">l</span><span class="spine spine--r">r</span></div>
    <div class="book" style="--cover: 0.5; --gaps: 2; --spines: 1.45; --back: 1; --depth: 2; --turn: 1; --scale: 0.9; z-index: 3"><div class="face">E</div><span class="spine spine--l">l</span><span class="spine spine--r">r</span></div>
  </div>
</body>"#,
        412,
        260,
    );
}

/// The computed transform of a box whose rule reads variables of its own
/// `style`, with and without `will-change`: the value with the variables
/// in it (it was empty: the variables of the node's `style` were not seen).
#[test]
fn the_computed_transform_reads_the_variables_of_the_style() {
    for hint in ["", "will-change: transform"] {
        let mut ui = Ui::with_threads(1);
        let page = format!(
            r#"<link rel="preset" href="html"><body style="margin: 0">
              <style>.book {{ position: absolute; width: 20px; height: 20px; {hint}; transform: translateX(calc(10px * var(--cover))) scale(var(--scale)) }}</style>
              <div id="b" class="book" style="--cover: 2; --scale: 0.5"></div>
            </body>"#
        );
        let root = ui.load_markup(&page).unwrap();
        ui.set_root(root).unwrap();
        ui.update(200.0, 200.0);
        let b = ui.find("b").unwrap();
        assert_eq!(ui.computed(b, "transform"), Some(Value::from("translateX(calc(10px * 2)) scale(0.5)")), "{hint}");
    }
}
