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
        "display: flex; flex-direction: column",
        "position: absolute; inset: 0; display: flex",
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

const FLEX_SPANS: &str = r#"<link rel="preset" href="html">
<body style="margin: 16px; font: 700 20px sans-serif; width: 308px">
  <style>
    .title { display: inline-flex; align-items: center; gap: 12px }
    .mark { width: 24px; height: 24px }
    .spine { position: relative; display: inline-block; width: 40px; height: 220px; margin: 16px 16px 0 0; vertical-align: top }
    .in { position: absolute; inset: 0; display: flex; flex-direction: column; align-items: center; justify-content: space-between; padding: 12px 0 }
    .name { min-height: 0; overflow: hidden; writing-mode: vertical-rl; white-space: nowrap }
    .foot { flex: none; display: flex; flex-direction: column; align-items: center }
    .tag { writing-mode: vertical-rl; white-space: nowrap; font-size: 12px }
  </style>
  <h2><span id="title" class="title"><svg id="mark" class="mark" viewBox="0 0 10 10"><rect width="10" height="10"/></svg><span id="words">Call the episode</span></span></h2>
  <p><span id="c" style="display: flex; justify-content: space-between; width: 280px"><span id="c1">On now</span><span id="c2">8d left to play</span></span></p>
  <p><span id="d" style="display: flex; flex-direction: column"><span id="d1">Big Brother</span><span id="d2">Play along</span></span></p>
  <span class="spine" id="sp"><span class="in" id="in"><span class="name" id="name">Aussie Shore</span> <span class="foot"><span class="tag" id="tag">S3 Ep 8</span></span></span></span>
  <div class="spine" id="dv"><div class="in" id="din"><div class="name" id="dname">Aussie Shore</div> <div class="foot"><div class="tag" id="dtag">S3 Ep 8</div></div></div></div>
</body>"#;

/// Spans with `display: flex` or `inline-flex` (or absolute and flex) in
/// text lay their children out as items, as in Chromium: (a) the words
/// after the icon of an inline-flex title (Chromium 266 x 34, the words
/// after the 24 px icon and a 12 px gap); (b) an absolute flex column with
/// `inset: 0` in a spine fills it, and its spans of vertical words lay out
/// as the same divs do (27 x 127, 17 x 47); (c) a flex row span of 280 px
/// with its two spans at its ends; (d) a flex column span: two lines as
/// wide as the paragraph.
#[test]
fn flex_spans_in_text_lay_out_their_items() {
    let ui = load(FLEX_SPANS, 340.0, 800.0);
    // (a)
    let (mark, words) = (rect(&ui, "mark"), rect(&ui, "words"));
    assert_eq!(words.0, mark.0 + 24.0 + 12.0, "{mark:?} {words:?}");
    assert!(words.2 > 150.0 && words.3 > 20.0, "the words have a box: {words:?}");
    let title = rect(&ui, "title");
    assert!((title.2 - (24.0 + 12.0 + words.2)).abs() < 0.01, "{title:?}");
    // (b)
    let (sp, inn) = (rect(&ui, "sp"), rect(&ui, "in"));
    assert_eq!(inn, sp, "inset: 0 fills the spine");
    let at = |id: &str, of: (f32, f32, f32, f32)| {
        let r = rect(&ui, id);
        (r.0 - of.0, r.1 - of.1, r.2, r.3)
    };
    let dv = rect(&ui, "dv");
    let near = |a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)| [a.0 - b.0, a.1 - b.1, a.2 - b.2, a.3 - b.3].iter().all(|d| d.abs() < 0.01);
    assert!(near(at("name", sp), at("dname", dv)), "{:?} {:?}", at("name", sp), at("dname", dv));
    assert!(near(at("tag", sp), at("dtag", dv)), "{:?} {:?}", at("tag", sp), at("dtag", dv));
    assert!(rect(&ui, "name").2 > 10.0 && rect(&ui, "name").3 > 100.0, "{:?}", rect(&ui, "name"));
    // (c)
    let (c, c1, c2) = (rect(&ui, "c"), rect(&ui, "c1"), rect(&ui, "c2"));
    assert_eq!(c.2, 280.0);
    assert_eq!(c1.0, c.0);
    assert!((c2.0 + c2.2 - (c.0 + 280.0)).abs() < 0.01, "{c2:?}");
    assert!(c1.2 < 120.0 && c2.2 < 200.0, "as wide as their words: {c1:?} {c2:?}");
    // (d)
    let (d, d1, d2) = (rect(&ui, "d"), rect(&ui, "d1"), rect(&ui, "d2"));
    assert_eq!((d.2, d1.2, d2.2), (308.0, 308.0, 308.0), "as wide as the paragraph");
    assert_eq!(d2.1, d1.1 + d1.3, "two lines");
    assert_eq!(d.3, d1.3 + d2.3);
}

/// The flex spans change their display, the spine its size: an update
/// equals a full build.
#[test]
fn flex_spans_in_text_update_like_a_full_build() {
    let steps: Vec<Step> = vec![
        Box::new(|ui| ui.set_style(ui.find("c").unwrap(), "display: inline").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("title").unwrap(), "display: inline-block").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("sp").unwrap(), "height: 150px").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("c").unwrap(), "display: flex; flex-direction: column").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("title").unwrap(), "").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("in").unwrap(), "inset: 10px auto auto 0").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("d").unwrap(), "display: grid; grid-template-columns: 1fr 1fr").unwrap()),
    ];
    // (a box for the icon: a full build names an inline svg anew)
    let page = FLEX_SPANS.replace(r#"<svg id="mark" class="mark" viewBox="0 0 10 10"><rect width="10" height="10"/></svg>"#, r#"<span id="mark" class="mark"></span>"#);
    let mut inc = load(&page, 340.0, 800.0);
    let mut full = load(&page, 340.0, 800.0);
    for (k, step) in steps.iter().enumerate() {
        step(&mut inc);
        step(&mut full);
        inc.update(340.0, 800.0);
        full.frame.invalidate();
        full.update(340.0, 800.0);
        same(&mut inc, &mut full, &format!("step {k}"));
    }
}

/// A flex span in a button (litty's store card: the price row with a
/// note in a `<small>`): a row as wide as the button's content, as high as
/// its line, its two children at its ends. Chromium: the row 189 x 15 at
/// 18, 34, the note at its right end (157.5 + 49.5 = 207).
#[test]
fn a_flex_span_in_a_button_lays_out_its_items() {
    let ui = load(
        r#"<link rel="preset" href="html"><body style="margin: 0; padding: 10px; font: 14px sans-serif">
          <style>
            .mcard { display: flex; flex-direction: column; width: 205px; padding: 8px; border: 0; text-align: left; font: inherit }
            .mcard-price { display: flex; align-items: center; justify-content: space-between; font-size: 13px }
            .mcard-note--low { font-size: 11px }
          </style>
          <button id="b" class="mcard" type="button"><span id="name">Goodie</span><span id="price" class="mcard-price"><span id="cost">120</span><small id="note" class="mcard-note--low">Only 3 left</small></span></button>
        </body>"#,
        400.0,
        300.0,
    );
    let (name, price, cost, note) = (rect(&ui, "name"), rect(&ui, "price"), rect(&ui, "cost"), rect(&ui, "note"));
    assert_eq!((price.0, price.2), (18.0, 189.0), "{price:?}");
    assert_eq!(price.1, name.1 + name.3, "under the name: {name:?} {price:?}");
    assert!(price.3 > 10.0, "as high as its line: {price:?}");
    assert_eq!(cost.0, 18.0);
    assert!((note.0 + note.2 - 207.0).abs() < 0.01, "at the right end: {note:?}");
    assert!(note.2 > 30.0 && note.2 < 80.0, "as wide as its words: {note:?}");
}

/// A span in a text has the box of its own letters (getBoundingClientRect),
/// not the text's: the count in the label of a flex button (litty's "All
/// 4" filter). Chromium: the label 36.5 wide, the count 7.1 wide at 29.5
/// in it (after "All" and its 8 px margin). The same box for a piece on two
/// lines: from the first line's top to the last line's bottom.
#[test]
fn a_piece_has_the_box_of_its_letters() {
    let ui = load(
        r#"<link rel="preset" href="html"><body style="margin: 16px; font: 700 13px sans-serif">
          <style>
            button { display: inline-flex; align-items: center; gap: 4px; padding: 0; border: 0; background: none }
            .label { overflow: hidden; text-overflow: ellipsis; white-space: nowrap }
            .n { margin-left: 8px; font-weight: 300 }
          </style>
          <button><span class="label" id="label">All<span class="n" id="n">4</span></span><span>v</span></button>
          <p id="p" style="width: 60px">one <b id="b">two three four</b> five</p>
        </body>"#,
        300.0,
        300.0,
    );
    let (label, n) = (rect(&ui, "label"), rect(&ui, "n"));
    assert!(n.2 > 4.0 && n.2 < 12.0, "as wide as its digit: {n:?}");
    assert!((n.0 + n.2 - (label.0 + label.2)).abs() < 0.01, "at the end of the label: {label:?} {n:?}");
    assert!(n.0 - label.0 > 8.0 + 15.0, "after the word and the margin: {label:?} {n:?}");
    assert_eq!((n.1, n.3), (label.1, label.3), "on the label's line");
    // a piece on more lines: from its first letter's line to its last
    let (p, b) = (rect(&ui, "p"), rect(&ui, "b"));
    assert!(b.3 > p.3 / 2.0 && b.1 >= p.1 && b.2 <= p.2 + 0.01, "{p:?} {b:?}");
    assert_eq!(b.1, p.1, "from the first line: {p:?} {b:?}");
}

const FILLS: &str = r#"<link rel="preset" href="html"><body style="margin: 0; padding: 10px; display: flex; gap: 10px; font: 14px sans-serif">
  <style>
    .host { position: relative; display: block; width: 64px; height: 64px; overflow: hidden; flex: none }
    .host .pic { position: absolute; inset: 0; width: 100%; height: 100% }
    .host .half { position: absolute; right: 0; bottom: 0; width: 50%; height: calc(50% - 2px); padding: 1px; box-sizing: border-box }
  </style>
  <span class="host" id="h1"><svg id="p1" class="pic" width="300" height="300" viewBox="0 0 10 10"><rect width="10" height="10"/></svg></span>
  <span class="host" id="h2"><svg id="p2" class="pic" width="300" height="300" viewBox="0 0 10 10"><rect width="10" height="10"/></svg><b>AB</b></span>
  <span class="host" id="h3">AB<svg id="p3" class="pic" width="300" height="300" viewBox="0 0 10 10"><rect width="10" height="10"/></svg> CD</span>
  <span class="host" id="h4"><span>AB<svg id="p4" class="pic" width="300" height="300" viewBox="0 0 10 10"><rect width="10" height="10"/></svg></span></span>
  <span class="host" id="h5"><show when="true"><svg id="p5" class="pic" width="300" height="300" viewBox="0 0 10 10"><rect width="10" height="10"/></svg></show>AB</span>
  <div class="host" id="h6"><svg id="p6" class="pic" width="300" height="300" viewBox="0 0 10 10"><rect width="10" height="10"/></svg><i>AB</i></div>
  <div class="host" id="h7">AB <span id="p7" class="half">x</span></div>
  <div class="host" id="h8"><show when={true}><span id="p8" style="position: absolute; left: 10px; top: 10px; right: 10px; bottom: 10px"></span></show> <b>AB</b></div>
</body>"#;

/// An absolute box with insets and sizes in percent beside words or an
/// element (a piece of a line) has the sizes it has alone: of the box it
/// is placed against, not of nothing (gap 92 of the litty port). Chromium:
/// each picture 64 x 64 at its box's corner; the half box 32 x 30 at the
/// bottom right.
#[test]
fn an_absolute_box_in_a_line_sizes_against_its_holder() {
    let ui = load(FILLS, 600.0, 200.0);
    for k in 1..=6 {
        let (h, p) = (rect(&ui, &format!("h{k}")), rect(&ui, &format!("p{k}")));
        assert_eq!(p, (h.0, h.1, 64.0, 64.0), "picture {k}");
    }
    let (h, p) = (rect(&ui, "h7"), rect(&ui, "p7"));
    assert_eq!(p, (h.0 + 32.0, h.1 + 34.0, 32.0, 30.0));
    // a box sized by its insets alone, in a show among words (gap 94)
    let (h, p) = (rect(&ui, "h8"), rect(&ui, "p8"));
    assert_eq!(p, (h.0 + 10.0, h.1 + 10.0, 44.0, 44.0));
}

/// The holder's size, the picture's sizes and its words change: an update
/// equals a full build.
#[test]
fn an_absolute_box_in_a_line_updates_like_a_full_build() {
    let steps: Vec<Step> = vec![
        Box::new(|ui| ui.set_style(ui.find("h2").unwrap(), "width: 90px; height: 40px").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("p2").unwrap(), "width: 50%").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("h4").unwrap(), "height: 100px").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("h6").unwrap(), "width: 30px").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("h8").unwrap(), "width: 100px; height: 30px").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("p7").unwrap(), "position: static").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("p7").unwrap(), "").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("p2").unwrap(), "").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("h2").unwrap(), "").unwrap()),
    ];
    // (words in place of the svg pictures: their pictures have ids of
    // the process, which differ between the two UIs)
    let page = FILLS.replace(r#" width="300" height="300" viewBox="0 0 10 10"><rect width="10" height="10"/></svg>"#, ">x</em>").replace("<svg", "<em");
    let mut inc = load(&page, 600.0, 200.0);
    let mut full = load(&page, 600.0, 200.0);
    for (k, step) in steps.iter().enumerate() {
        step(&mut inc);
        step(&mut full);
        inc.update(600.0, 200.0);
        full.frame.invalidate();
        full.update(600.0, 200.0);
        same(&mut inc, &mut full, &format!("step {k}"));
    }
    // the picture follows its holder's new size
    let mut ui = load(FILLS, 600.0, 200.0);
    ui.set_style(ui.find("h2").unwrap(), "width: 90px; height: 40px").unwrap();
    ui.update(600.0, 200.0);
    let (h, p) = (rect(&ui, "h2"), rect(&ui, "p2"));
    assert_eq!(p, (h.0, h.1, 90.0, 40.0));
}

const AVATARS: &str = r#"<link rel="preset" href="html"><body style="margin: 0; font: 16px sans-serif">
  <style>
    .row { display: flex; align-items: flex-start; gap: 8px; height: 48px }
    .lb-face { display: grid; place-items: center; flex: none; width: 48px; height: 48px }
    .ig-face--bare { display: contents }
    .avatar { position: relative; flex-shrink: 0; display: inline-block; width: 40px; height: 40px }
    .pic { position: absolute; left: 2px; top: 2px; width: calc(100% - 4px); height: calc(100% - 4px); z-index: 1 }
    .inner { position: absolute; inset: 2.5px; display: flex; align-items: center; justify-content: center; z-index: 1 }
    .ring { position: absolute; inset: 0; border: 2px solid; box-sizing: border-box; z-index: 2 }
  </style>
  <repeat each={rows}><div class="row"><span class="lb-face"><span class="ig-face ig-face--bare"><div class="avatar">
    <show when={item.pic}><img class="pic" alt="" src="none.png"></show>
    <show when={!item.pic}><div class="inner"><span>{item.initial}</span></div></show>
    <div class="ring"></div>
  </div></span></span><div class="info">{item.name}</div></div></repeat>
</body>"#;

fn avatar_rows(ui: &mut Ui, pics: [bool; 2]) {
    ui.set_list("rows", pics.iter().enumerate().map(|(i, &p)| Row::new(format!("r{i}")).with("pic", p).with("initial", "A").with("name", "Ada")).collect());
}

/// litty's avatar (gap 94): every child of the inline-block avatar is out
/// of the flow, through bare shows or not, so it has no line box and no
/// strut: it is 40 x 40 in the middle of its 48 x 48 grid cell, the picture (sized in
/// percent) 36 x 36 at 2, 2, the initials 35 x 35 at 2.5, 2.5, the ring
/// 40 x 40, the name on the row's top. The four ways of the two shows,
/// and an update equals a full build when they change.
#[test]
fn an_avatar_of_absolute_boxes_in_shows_has_no_line() {
    let check = |ui: &Ui, pics: [bool; 2]| {
        let sel = |s: &str| ui.select(s).unwrap();
        let (rows, avatars, rings, infos) = (sel(".row"), sel(".avatar"), sel(".ring"), sel(".info"));
        let (pics_n, inners) = (sel(".pic"), sel(".inner"));
        assert_eq!(pics_n.len(), pics.iter().filter(|p| **p).count());
        assert_eq!(inners.len(), pics.iter().filter(|p| !**p).count());
        let r = |n: NodeId| {
            let r = ui.layout(n).unwrap().rect;
            (r.x, r.y, r.width, r.height)
        };
        let (mut pi, mut ii) = (0, 0);
        for k in 0..2 {
            let (row, av) = (r(rows[k]), r(avatars[k]));
            assert_eq!(av, (row.0 + 4.0, row.1 + 4.0, 40.0, 40.0), "{pics:?} avatar {k}");
            assert_eq!(r(rings[k]), av, "{pics:?} ring {k}");
            assert_eq!(r(infos[k]).1, row.1, "{pics:?} the name on the row's top");
            if pics[k] {
                assert_eq!(r(pics_n[pi]), (av.0 + 2.0, av.1 + 2.0, 36.0, 36.0), "{pics:?} picture {k}");
                pi += 1;
            } else {
                assert_eq!(r(inners[ii]), (av.0 + 2.5, av.1 + 2.5, 35.0, 35.0), "{pics:?} initials {k}");
                ii += 1;
            }
        }
    };
    let all = [[true, true], [true, false], [false, true], [false, false]];
    for pics in all {
        let mut ui = Ui::with_threads(1);
        avatar_rows(&mut ui, pics);
        let root = ui.load_markup(AVATARS).unwrap();
        ui.set_root(root).unwrap();
        ui.update(400.0, 300.0);
        check(&ui, pics);
    }
    let mut inc = Ui::with_threads(1);
    let mut full = Ui::with_threads(1);
    for ui in [&mut inc, &mut full] {
        avatar_rows(ui, [true, false]);
        let root = ui.load_markup(AVATARS).unwrap();
        ui.set_root(root).unwrap();
        ui.update(400.0, 300.0);
    }
    for (k, pics) in [[false, true], [false, false], [true, true], [true, false]].into_iter().enumerate() {
        for ui in [&mut inc, &mut full] {
            ui.set_data("rows.r0.pic", pics[0]);
            ui.set_data("rows.r1.pic", pics[1]);
        }
        inc.update(400.0, 300.0);
        full.frame.invalidate();
        full.update(400.0, 300.0);
        check(&inc, pics);
        same(&mut inc, &mut full, &format!("step {k}"));
    }
    // the cell stops being a grid and is one again: the bare span is a line in it, then not
    for (k, style) in ["display: block", "display: flex", "display: grid"].into_iter().enumerate() {
        for ui in [&mut inc, &mut full] {
            let face = ui.select(".lb-face").unwrap()[0];
            ui.set_style(face, style).unwrap();
        }
        inc.update(400.0, 300.0);
        full.frame.invalidate();
        full.update(400.0, 300.0);
        same(&mut inc, &mut full, &format!("display step {k}"));
    }
    check(&inc, [true, false]);
}



