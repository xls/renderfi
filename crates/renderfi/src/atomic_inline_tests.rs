//! Atomic inline boxes with the HTML preset: an inline-block (or
//! inline-flex, inline-grid) span, a button, a field or a picture in a
//! line sits in that line as one object, laid out on its own. An absolute
//! span in a line takes no room there. The numbers are Chromium's (its
//! font is another one: widths that come from the text are compared with
//! each other, not with Chromium's).

use crate::*;

fn load(src: &str, w: f32, h: f32) -> Ui {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(src).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(w, h);
    ui
}

fn rect(ui: &Ui, id: &str) -> (f32, f32, f32, f32) {
    let r = ui.layout(ui.find(id).unwrap_or_else(|| panic!("no #{id}"))).unwrap().rect;
    (r.x, r.y, r.width, r.height)
}

const SLOTS: &str = r#"<link rel="preset" href="html"><body style="margin: 0; padding: 10px; font: 14px sans-serif">
  <style>.slot { display: inline-block; width: .68em; text-align: center }</style>
  <div id="d" style="font-size: 20px">in <span id="s1" class="slot">4</span><span id="s2" class="slot">2</span> days</div>
  <div id="plain" style="font-size: 20px">in days</div>
</body>"#;

/// `in <span class="slot">4</span><span class="slot">2</span> days`:
/// each slot is a box of .68em in the line, the line stays one line.
/// Chromium: each slot 13.6 wide, side by side, as high as the line.
#[test]
fn an_inline_block_span_is_a_box_in_its_line() {
    let ui = load(SLOTS, 400.0, 300.0);
    let (d, plain) = (rect(&ui, "d"), rect(&ui, "plain"));
    let (s1, s2) = (rect(&ui, "s1"), rect(&ui, "s2"));
    assert_eq!(s1.2, 13.6, "{s1:?}");
    assert_eq!(s2.2, 13.6, "{s2:?}");
    // (boxes in text are placed on whole pixels)
    assert!((s2.0 - s1.0 - 13.6).abs() < 1.0, "side by side: {s1:?} {s2:?}");
    assert_eq!((s1.1, s2.1), (d.1, d.1), "in the line");
    assert_eq!(s1.3, plain.3, "as high as a line of the text");
    assert_eq!(d.3, plain.3, "one line");
    assert!(s1.0 > d.0 + 10.0, "after the word: {s1:?}");
    // the slot's own text is centered in it
    let l = ui.layout(ui.find("s1").unwrap()).unwrap();
    let line = &l.text.as_ref().unwrap().lines[0];
    assert!((line.x + line.width / 2.0 - l.content.width / 2.0).abs() < 0.6, "{line:?}");
}

/// A span that becomes an inline-block and back, its width, a new slot:
/// an update equals a full build.
#[test]
fn inline_block_spans_update_like_a_full_build() {
    let steps: Vec<Step> = vec![
        Box::new(|ui| ui.set_style(ui.find("s1").unwrap(), "display: inline").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("s1").unwrap(), "display: inline-block; width: 40px").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("s2").unwrap(), "position: absolute; right: 0; top: 2px").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("d").unwrap(), "font-size: 30px; width: 120px").unwrap()),
        Box::new(|ui| {
            let s = ui.add(None, "span", "").unwrap();
            ui.add_class(s, "slot").unwrap();
            ui.set(s, "text", "7").unwrap();
            ui.insert_child(ui.context().node(ui.find("s1").unwrap()).unwrap().parent.unwrap(), 1, s).unwrap();
        }),
        Box::new(|ui| ui.set_style(ui.find("s2").unwrap(), "").unwrap()),
        Box::new(|ui| ui.destroy(ui.find("s1").unwrap()).unwrap()),
    ];
    let mut inc = load(SLOTS, 400.0, 300.0);
    let mut full = load(SLOTS, 400.0, 300.0);
    for (k, step) in steps.iter().enumerate() {
        step(&mut inc);
        step(&mut full);
        inc.update(400.0, 300.0);
        full.frame.invalidate();
        full.update(400.0, 300.0);
        same(&mut inc, &mut full, &format!("step {k}"));
    }
}

/// A change made to both UIs.
type Step = Box<dyn Fn(&mut Ui)>;

fn same(inc: &mut Ui, full: &mut Ui, what: &str) {
    for n in inc.context().tree().iter().map(|n| n.id).collect::<Vec<_>>() {
        let (a, b) = (inc.layout(n), full.layout(n));
        assert_eq!(a.is_some(), b.is_some(), "{what}: {n:?} has a layout");
        if let (Some(a), Some(b)) = (a, b) {
            assert_eq!(a.rect, b.rect, "{what}: rect of {n:?}");
            assert_eq!(a.is_span, b.is_span, "{what}: {n:?} is a span");
        }
    }
    assert_eq!(inc.dump_tree(), full.dump_tree(), "{what}: dump");
    assert!(inc.display_list().flatten() == full.display_list().flatten(), "{what}: display lists differ");
}

/// A button or a field alone in a block sits in a line at the start, as
/// wide as it wants; two buttons share the line. Chromium (in a 280 px
/// block): the button 52 wide, the field 185; the second button right
/// after the first. (The select is a widget: rf-widgets' tests/html.rs.)
#[test]
fn form_controls_alone_in_a_block_shrink_to_fit() {
    let ui = load(
        r#"<link rel="preset" href="html"><body style="margin: 0; padding: 10px; font: 14px sans-serif">
          <div id="d3" style="width: 280px"><button id="btn">Go on</button></div>
          <div id="d4" style="width: 280px"><input id="inp"></div>
          <div id="d6" style="width: 280px"><button id="b1">One</button><button id="b2">Two</button></div>
        </body>"#,
        400.0,
        400.0,
    );
    let (btn, inp) = (rect(&ui, "btn"), rect(&ui, "inp"));
    assert_eq!(btn.0, 10.0);
    assert!(btn.2 > 30.0 && btn.2 < 80.0, "{btn:?}");
    assert_eq!(inp.0, 10.0);
    assert!(inp.2 > 100.0 && inp.2 < 200.0, "{inp:?}");
    let (b1, b2) = (rect(&ui, "b1"), rect(&ui, "b2"));
    assert_eq!(b1.1, b2.1, "one line: {b1:?} {b2:?}");
    // (boxes in text are placed on whole pixels)
    assert!((b2.0 - b1.0 - b1.2).abs() < 1.0, "{b1:?} {b2:?}");
    // the block is as high as the line with the button
    assert_eq!(rect(&ui, "d6").3, b1.3.max(rect(&ui, "d3").3));
}

/// An absolute span in a line with words takes no room in the line. With
/// insets it is placed against the block; on an axis without insets it
/// stays where it would be in the line. Chromium: `abs` at 4 from the
/// right of the 200 px block and 3 from its top; `static` after "and" on
/// the line's top; the words keep one line.
#[test]
fn an_absolute_span_in_a_line_takes_no_room() {
    let page = |abs: &str| {
        format!(
            r#"<link rel="preset" href="html"><body style="margin: 0; padding: 10px; font: 14px sans-serif">
              <div id="d" style="position: relative; width: 200px">Some words <span id="ab" style="{abs}">abs</span> and <span id="st" style="{abs}; top: auto; right: auto">static</span> more</div>
              <div id="plain" style="width: 200px">Some words and more</div>
            </body>"#
        )
    };
    let ui = load(&page("position: absolute; top: 3px; right: 4px"), 400.0, 300.0);
    let (d, ab, st) = (rect(&ui, "d"), rect(&ui, "ab"), rect(&ui, "st"));
    assert_eq!(d.3, rect(&ui, "plain").3, "one line");
    assert_eq!((ab.0 + ab.2, ab.1), (d.0 + 200.0 - 4.0, d.1 + 3.0), "{ab:?}");
    assert!(ab.2 > 15.0 && ab.2 < 40.0, "as wide as its word: {ab:?}");
    assert_eq!(st.1, d.1, "the line's top");
    // where it would be: after "Some words  and " (the absolute boxes take no room)
    let flow = load(&page("display: inline"), 400.0, 300.0);
    let line = flow.context().node(flow.find("d").unwrap()).unwrap().children[0];
    let l = flow.layout(line).unwrap();
    let words = l.text.as_ref().unwrap();
    let at = words.caret("Some words abs and ".len()).0;
    assert!(st.0 > d.0 + 40.0 && st.0 < d.0 + at, "{st:?} {at}");
}

/// Random changes of spans in lines (inline, inline-block, inline-flex,
/// absolute, fixed), of the blocks around them (width, padding, position)
/// and of the window: an update after each equals a full build.
#[test]
fn random_atomic_inline_changes_equal_full_builds() {
    const PAGE: &str = r#"<link rel="preset" href="html"><body style="margin: 0">
      <div id="c0" style="position: relative">one <span>two</span> three <span>four</span></div>
      <div id="c1">a <b>bold <span>inner</span></b> c<button>Go</button></div>
      <div id="c2"><button>x</button><input></div>
    </body>"#;
    let styles = [
        "display: inline",
        "display: inline-block; width: 30px",
        "display: inline-block; padding: 4px; border: 1px solid red",
        "display: inline-flex; gap: 2px",
        "position: absolute; top: 2px; right: 5px",
        "position: absolute",
        "position: absolute; bottom: 0; left: 10%",
        "position: fixed; bottom: 3px; left: 3px",
        "display: none",
        "display: block; width: 50px",
        "position: relative; display: block",
    ];
    for seed in [1u64, 2, 3] {
        let mut rng = rf_util::Rng::new(seed);
        let mut inc = load(PAGE, 300.0, 300.0);
        let mut full = load(PAGE, 300.0, 300.0);
        let mut size = (300.0, 300.0);
        for k in 0..60 {
            let block = inc.find(&format!("c{}", rng.below(3))).unwrap();
            let op = rng.below(6);
            let style = styles[rng.below(styles.len())];
            let n = rng.below(8);
            let w = 80 + rng.below(200);
            if op == 5 {
                size = (200.0 + rng.below(200) as f32, 150.0 + rng.below(200) as f32);
            }
            let apply = |ui: &mut Ui| {
                // what is in the block, in tree order
                let mut all = Vec::new();
                let mut stack = vec![block];
                while let Some(x) = stack.pop() {
                    let kids = ui.context().node(x).unwrap().children.clone();
                    stack.extend(kids.iter().rev());
                    if x != block {
                        all.push(x);
                    }
                }
                match op {
                    0 | 1 => {
                        if let Some(&s) = all.get(n % all.len().max(1)) {
                            ui.set_style(s, style).unwrap();
                        }
                    }
                    2 => ui.set_style(block, &format!("width: {w}px; padding: {n}px; position: {}", if n.is_multiple_of(2) { "relative" } else { "static" })).unwrap(),
                    3 => {
                        let Some(&line) = ui.context().node(block).unwrap().children.first() else { return };
                        let s = ui.add(None, "span", "").unwrap();
                        ui.set(s, "text", "new words").unwrap();
                        ui.set_style(s, style).unwrap();
                        let at = ui.context().node(line).unwrap().children.len().min(n);
                        ui.insert_child(line, at, s).unwrap();
                    }
                    4 if all.len() > 2 => ui.destroy(all[n % all.len()]).unwrap(),
                    _ => {}
                }
            };
            apply(&mut inc);
            apply(&mut full);
            inc.update(size.0, size.1);
            full.frame.invalidate();
            full.update(size.0, size.1);
            same(&mut inc, &mut full, &format!("seed {seed} step {k}"));
        }
    }
}

/// An empty span alone in a block makes no line: the block is 0 high, as
/// in Chromium. A span with room at its sides (padding) makes one, and so
/// does a span with a word; an empty span with a height has it.
#[test]
fn an_empty_span_makes_no_line() {
    let ui = load(
        r#"<link rel="preset" href="html"><body style="margin: 0; font: 14px sans-serif">
          <div id="empty"><span id="e"></span></div>
          <div id="padded"><span style="padding: 0 5px"></span></div>
          <div id="word"><span>x</span></div>
          <div id="sized"><span style="display: block; height: 8px"></span></div>
        </body>"#,
        300.0,
        300.0,
    );
    assert_eq!(rect(&ui, "empty").3, 0.0);
    assert_eq!(rect(&ui, "e").3, 0.0);
    let line = rect(&ui, "word").3;
    assert!(line > 10.0, "{line}");
    assert_eq!(rect(&ui, "padded").3, line);
    assert_eq!(rect(&ui, "sized").3, 8.0);
}

const PIC: &str = r#"<link rel="preset" href="html"><body style="margin: 0; padding: 10px; font: 14px sans-serif">
  <style>
    .pic { position: relative; display: block; width: 120px; aspect-ratio: 1; margin-bottom: 8px }
    .time { position: absolute; top: 0; left: 0; padding: 4px 8px }
  </style>
  <span id="pic" class="pic"><span id="time" class="time">9:30pm</span></span>
  <div id="after">after</div>
</body>"#;

/// A span with `display: block` set is a block container, whatever its
/// tag: an absolute span in it is placed against it, as wide as its words.
/// Chromium: the picture 120 x 120 at 10, 10; the tag at 10, 10, 62.7 x 24
/// (its font: 16 px lines); the block after it at 138.
#[test]
fn a_span_made_a_block_holds_its_absolute_span() {
    let ui = load(PIC, 400.0, 420.0);
    assert_eq!(rect(&ui, "pic"), (10.0, 10.0, 120.0, 120.0));
    let (x, y, w, h) = rect(&ui, "time");
    assert_eq!((x, y), (10.0, 10.0));
    assert!(w > 50.0 && w < 80.0, "as wide as its words and padding: {w}");
    assert_eq!(h, rect(&ui, "after").3 + 8.0, "one line and the padding");
    assert_eq!(rect(&ui, "after").1, 138.0);
}

/// The span changes its display and its size: an update equals a full build.
#[test]
fn a_span_made_a_block_updates_like_a_full_build() {
    let steps: Vec<Step> = vec![
        Box::new(|ui| ui.set_style(ui.find("pic").unwrap(), "display: inline").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("pic").unwrap(), "display: block; width: 60px").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("time").unwrap(), "left: auto; right: 0").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("pic").unwrap(), "").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("time").unwrap(), "position: static").unwrap()),
    ];
    let mut inc = load(PIC, 400.0, 420.0);
    let mut full = load(PIC, 400.0, 420.0);
    for (k, step) in steps.iter().enumerate() {
        step(&mut inc);
        step(&mut full);
        inc.update(400.0, 420.0);
        full.frame.invalidate();
        full.update(400.0, 420.0);
        same(&mut inc, &mut full, &format!("step {k}"));
    }
}
