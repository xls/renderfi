//! Spans that are boxes (HTML preset: blockified, in a flex container or
//! beside blocks) paint like the same elements written as `div`s: in the
//! paint order of positioned boxes.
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
