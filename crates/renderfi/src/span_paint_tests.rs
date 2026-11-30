//! Spans that are boxes (HTML preset: blockified, in a flex container or
//! beside blocks) paint like the same elements written as `div`s: in the
//! 3D space of their parent, and in the paint order of positioned boxes.
//! The anonymous text around such a span has no box: it is passed.

use crate::*;

fn picture(src: &str, w: u32, h: u32) -> Surface {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(src).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(w as f32, h as f32);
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

/// A book shelf of the web (litty's Play page): each book is a
/// `preserve-3d` box turned in Y, with a face and two spines (absolute,
/// `backface-visibility: hidden`) turned by 90 degrees. Chromium: five
/// upright rectangles, the spines of the turned books (yellow, yellow,
/// the middle face, blue, blue). The spines written as spans draw as the
/// spines written as divs.
const SHELF: &str = r#"<link rel="preset" href="html">
<body style="background: #111; margin: 0; padding: 10px; font: 700 12px sans-serif">
  <style>
    .stage { position: relative; width: 392px; height: 240px; overflow: hidden; perspective: 1600px; perspective-origin: 50% 45%; background: #223 }
    .book { position: absolute; top: 10px; left: 50%; width: 120px; height: 200px; margin-left: -60px; transform-style: preserve-3d;
      transform: translateX(calc(120px * var(--cover) + 8px * var(--gaps) + 32px * var(--spines))) translateZ(calc(-60px * var(--back) - 6px * var(--depth))) rotateY(calc(90deg * var(--turn))) scale(var(--scale)) }
    .face, .spine { position: absolute; top: 0; height: 100%; overflow: hidden; backface-visibility: hidden }
    .face { left: 0; width: 100%; transform: translateZ(16px); background: #c33 }
    .spine { left: calc(50% - 16px); width: 32px; background: #3a3 }
    .spine--l { transform: rotateY(-90deg) translateZ(60px); background: #39c }
    .spine--r { transform: rotateY(90deg) translateZ(60px); background: #cc3 }
  </style>
  <div class="stage">
    <div class="book" style="--cover: -0.5; --gaps: -2; --spines: -1.45; --back: 1; --depth: 2; --turn: -1; --scale: 0.9; z-index: 3"><div class="face">A</div><TAG class="spine spine--l">l</TAG><TAG class="spine spine--r">r</TAG></div>
    <div class="book" style="--cover: -0.5; --gaps: -1; --spines: -0.5; --back: 1; --depth: 1; --turn: -1; --scale: 1; z-index: 4"><div class="face">B</div><TAG class="spine spine--l">l</TAG><TAG class="spine spine--r">r</TAG></div>
    <div class="book" style="--cover: 0; --gaps: 0; --spines: 0; --back: 0; --depth: 0; --turn: 0; --scale: 1; z-index: 5"><div class="face">C</div><TAG class="spine spine--l">l</TAG><TAG class="spine spine--r">r</TAG></div>
    <div class="book" style="--cover: 0.5; --gaps: 1; --spines: 0.5; --back: 1; --depth: 1; --turn: 1; --scale: 1; z-index: 4"><div class="face">D</div><TAG class="spine spine--l">l</TAG><TAG class="spine spine--r">r</TAG></div>
    <div class="book" style="--cover: 0.5; --gaps: 2; --spines: 1.45; --back: 1; --depth: 2; --turn: 1; --scale: 0.9; z-index: 3"><div class="face">E</div><TAG class="spine spine--l">l</TAG><TAG class="spine spine--r">r</TAG></div>
  </div>
</body>"#;

#[test]
fn spans_take_part_in_the_3d_space_of_their_parent() {
    let spans = picture(&SHELF.replace("TAG", "span"), 412, 260);
    let divs = picture(&SHELF.replace("TAG", "div"), 412, 260);
    assert_eq!(differ(&spans, &divs), 0, "the spans draw as the divs");
    // the spines that face out: yellow on the left, blue on the right
    let count = |c: u32| (0..spans.height()).flat_map(|y| (0..spans.width()).map(move |x| (x, y))).filter(|&(x, y)| spans.pixel(x, y) == c).count();
    assert!(count(0xFFCC_CC33) > 2000, "yellow spines: {}", count(0xFFCC_CC33));
    assert!(count(0xFF33_99CC) > 2000, "blue spines: {}", count(0xFF33_99CC));
}

/// A card (litty's episode card): a picture that fills it (absolute,
/// first), then a head and a paper that are `position: relative`. All
/// three are positioned without a z-index: they paint in tree order, so
/// the paper is over the picture. Chromium: the same for divs and spans,
/// in a button and in a div.
const CARD: &str = r#"<link rel="preset" href="html">
<body style="background: #111; color: white; margin: 0; padding: 10px; font: 700 14px sans-serif">
  <style>
    .card { position: relative; display: flex; flex-direction: column; width: 120px; height: 213px; padding: 0; border: 0; background: #333; color: white; text-align: left; overflow: hidden }
    .pic { position: absolute; inset: 0; background: #c33 }
    .head { position: relative; isolation: isolate; flex: 1 1 0; min-height: 0 }
    .paper { position: relative; display: flex; flex-direction: column; flex: none; margin-top: -48px; padding: 48px 8px 8px; background: #3a3 }
  </style>
  <div style="display: flex; gap: 10px">
    <button type="button" class="card"><TAG class="pic"></TAG><TAG class="head">S7</TAG><TAG class="paper"><TAG>EPISODE 22</TAG><TAG>PLAY</TAG></TAG></button>
    <div class="card"><TAG class="pic"></TAG><TAG class="head">S7</TAG><TAG class="paper"><TAG>EPISODE 22</TAG><TAG>PLAY</TAG></TAG></div>
  </div>
</body>"#;

#[test]
fn positioned_spans_paint_in_tree_order() {
    let spans = picture(&CARD.replace("TAG", "span"), 280, 240);
    let divs = picture(&CARD.replace("TAG", "div"), 280, 240);
    assert_eq!(differ(&spans, &divs), 0, "the spans draw as the divs");
    // the paper (green) is over the picture (red) at the foot of each card
    assert_eq!(spans.pixel(14, 214), 0xFF33_AA33, "the paper of the card in the button");
    assert_eq!(spans.pixel(144, 214), 0xFF33_AA33, "the paper of the card in the div");
    assert_eq!(spans.pixel(100, 100), 0xFFCC_3333, "the picture above the paper");
}

/// The spine of a turned book is hit, and has its box on screen, as it is
/// drawn: the 3D space passes the anonymous text without a box around a
/// spine that is a span, as it does when the spine is drawn. (litty's
/// shelf: a click on the spine of the book right of the middle brings that
/// book round; with spans it was refused as hidden, 0 wide.)
#[test]
fn a_turned_span_is_hit_where_it_is_drawn() {
    let load = |tag: &str| {
        let mut ui = Ui::with_threads(1);
        let root = ui.load_markup(&SHELF.replace("TAG", tag)).unwrap();
        ui.set_root(root).unwrap();
        ui.update(412.0, 260.0);
        ui
    };
    let (spans, divs) = (load("span"), load("div"));
    // the left spine of the fourth book faces out (blue)
    let spine = |ui: &Ui| ui.select(".spine--l").unwrap()[3];
    let (a, b) = (spans.screen_rect(spine(&spans)).unwrap(), divs.screen_rect(spine(&divs)).unwrap());
    assert!(a.width > 10.0 && a.height > 100.0, "{a:?}");
    for (x, y) in [(a.x, b.x), (a.y, b.y), (a.width, b.width), (a.height, b.height)] {
        assert!((x - y).abs() < 0.01, "the span's box on screen is the div's: {a:?} {b:?}");
    }
    let (cx, cy) = (a.x + a.width / 2.0, a.y + a.height / 2.0);
    assert_eq!(spans.hit_test(cx, cy), Some(spine(&spans)), "the spine takes the click");
    assert_eq!(divs.hit_test(cx, cy), Some(spine(&divs)));
}
