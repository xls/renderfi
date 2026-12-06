//! The demo "Shapes that morph" (effects/shapes): each clip-path blends
//! into its hover shape point by point, and no shape reaches the edge of
//! its box at any step, also where the easing goes past the end. What is
//! outside the box is not drawn (in a browser too), so a shape that
//! reaches the edge looks cut off. (The speech bubble fills its box by
//! design; its tail moves along the bottom edge only.)
use renderfi::{Surface, Ui};

const BG: u32 = 0xFF1A_1B26;
const IDS: [&str; 4] = ["s1", "s2", "s3", "s4"];

fn demo() -> Ui {
    // `:hover` as a class, so the test sets it on all shapes at once
    let css = include_str!("../assets/demos/effects/shapes.css").replace(":hover", ".h");
    let markup = format!(
        r##"<box style="padding: 20px; width: 840px; height: 220px; background-color: #1a1b26">
  <style>{css}</style>
  <box class="demo e-shapes"><box class="row">
    <box class="cell"><box id="s1" class="shape blob"/></box>
    <box class="cell"><box id="s2" class="shape play"/></box>
    <box class="cell"><box id="s3" class="shape bubble"/></box>
    <box class="cell"><box id="s4" class="shape star"/></box>
  </box></box>
</box>"##
    );
    let mut ui = Ui::new();
    let root = ui.load_markup(&markup).expect("the demo loads");
    ui.set_root(root).unwrap();
    assert!(ui.take_warnings().is_empty());
    ui
}

/// The pixels of each shape's border box, in rows.
fn boxes(ui: &mut Ui, s: &Surface) -> Vec<Vec<Vec<u32>>> {
    let rows: Vec<&[u32]> = s.rows().collect();
    IDS.iter()
        .map(|id| {
            let node = ui.find(id).unwrap();
            let r = ui.screen_rect(node).unwrap();
            let (x0, y0) = (r.x.round() as usize, r.y.round() as usize);
            let (x1, y1) = (x0 + r.width.round() as usize, y0 + r.height.round() as usize);
            rows[y0..y1].iter().map(|row| row[x0..x1].to_vec()).collect()
        })
        .collect()
}

fn near(a: u32, b: u32) -> bool {
    (0..4).all(|c| ((a >> (c * 8)) & 0xFF).abs_diff((b >> (c * 8)) & 0xFF) <= 2)
}

#[test]
fn the_shapes_morph_and_stay_inside_their_boxes() {
    let (w, h) = (880u32, 260u32);
    let mut ui = demo();
    let shot = |ui: &mut Ui| {
        let mut s = Surface::new(w, h);
        ui.render_into(&mut s, 1.0);
        boxes(ui, &s)
    };
    ui.set_time(0.0);
    let rest = shot(&mut ui);
    for id in IDS {
        let node = ui.find(id).unwrap();
        ui.set_class(node, "h", true).unwrap();
    }
    let mut frames = Vec::new();
    for ms in (0..=800).step_by(20) {
        ui.set_time(ms as f64 / 1000.0);
        frames.push((ms, shot(&mut ui)));
    }
    let end = &frames.last().unwrap().1;
    for (ms, f) in &frames {
        for (i, b) in f.iter().enumerate().filter(|(i, _)| IDS[*i] != "s3") {
            let (bw, bh) = (b[0].len(), b.len());
            let edge = (0..bw).flat_map(|x| [b[0][x], b[bh - 1][x]]).chain((0..bh).flat_map(|y| [b[y][0], b[y][bw - 1]]));
            assert!(edge.into_iter().all(|p| near(p, BG)), "{}: at {ms} ms the shape reaches the edge of its box", IDS[i]);
        }
    }
    // the start is the shape at rest; half way it is neither shape: it
    // blends (a pair that does not blend jumps at the end)
    assert_eq!(frames[0].1, rest);
    let mid = &frames.iter().find(|(ms, _)| *ms == 200).unwrap().1;
    for i in 0..IDS.len() {
        assert_ne!(rest[i], end[i], "{}: the hover shape is another shape", IDS[i]);
        assert!(mid[i] != rest[i] && mid[i] != end[i], "{}: the clip-path does not blend", IDS[i]);
    }
}
