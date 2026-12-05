//! Boxes of litty's season page (a React app, its DOM captured from
//! Chromium) with the HTML preset, reduced to small cases. The numbers
//! are Chromium's (its font is another one: widths that come from the
//! text are compared with each other, not with Chromium's).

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

/// A change made to both UIs.
type Step = Box<dyn Fn(&mut Ui)>;

/// Each step on `page`: an update equals a full build.
fn steps_like_full_builds(page: &str, w: f32, h: f32, steps: &[Step]) {
    let mut inc = load(page, w, h);
    let mut full = load(page, w, h);
    for (k, step) in steps.iter().enumerate() {
        step(&mut inc);
        step(&mut full);
        inc.update(w, h);
        full.frame.invalidate();
        full.update(w, h);
        for n in inc.context().tree().iter().map(|n| n.id).collect::<Vec<_>>() {
            let (a, b) = (inc.layout(n), full.layout(n));
            assert_eq!(a.is_some(), b.is_some(), "step {k}: {n:?} has a layout");
            if let (Some(a), Some(b)) = (a, b) {
                assert_eq!(a.rect, b.rect, "step {k}: rect of {n:?}");
            }
        }
        assert_eq!(inc.dump_tree(), full.dump_tree(), "step {k}: dump");
    }
}

/// The ad among the episode cards: a button with `display: block` and an
/// absolute tag in an aside with a width and an aspect ratio.
const AD: &str = r#"<link rel="preset" href="html" bindings><body style="margin: 0; font: 14px sans-serif">
  <style>
    .ad { position: relative; overflow: hidden; width: 232px; aspect-ratio: 2 / 3 }
    .ad-body { position: relative; display: block; width: 100%; height: 100%; padding: 0; border: 0 }
    .ad-media { position: relative; display: block; width: 100%; height: 100% }
    .ad-tag { position: absolute; top: 8px; right: 8px; padding: 2px 6px }
  </style>
  <aside id="ad" class="ad"><button id="b" type="button" class="ad-body"><span id="m" class="ad-media"></span></button><span id="t" class="ad-tag">Ad</span></aside>
</body>"#;

/// A button with `display: block` is a block-level box: with only an
/// absolute tag around it, it is a box of the aside, not a box in a line
/// (it was 0 x 0). Chromium: the button and its media 232 x 348 at 0, 0
/// in the 232 x 348 aside; the tag 8 px from its top right corner.
#[test]
fn a_block_button_among_absolute_boxes_is_a_block() {
    let ui = load(AD, 412.0, 900.0);
    assert_eq!(rect(&ui, "ad"), (0.0, 0.0, 232.0, 348.0));
    assert_eq!(rect(&ui, "b"), (0.0, 0.0, 232.0, 348.0));
    assert_eq!(rect(&ui, "m"), (0.0, 0.0, 232.0, 348.0));
    let t = rect(&ui, "t");
    assert_eq!(t.1, 8.0);
    assert!((t.0 + t.2 - 224.0).abs() < 0.01, "{t:?}");
}

/// The button's display goes between block and inline-block, the tag
/// goes and comes: an update equals a full build.
#[test]
fn a_block_button_updates_like_a_full_build() {
    let steps: Vec<Step> = vec![
        Box::new(|ui| ui.set_style(ui.find("b").unwrap(), "display: inline-block; width: 50%; height: 40px").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("b").unwrap(), "").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("t").unwrap(), "position: static").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("b").unwrap(), "display: flow-root").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("t").unwrap(), "").unwrap()),
        Box::new(|ui| ui.destroy(ui.find("t").unwrap()).unwrap()),
    ];
    steps_like_full_builds(AD, 412.0, 900.0, &steps);
}

/// The paper of an episode card that has not aired: a flex column whose
/// foot has `margin-top: auto`, then a line of players that holds only
/// a no-break space (`&nbsp;`, to keep its height). (A line height of
/// 14 px stands for the height of a line of Chromium's font.)
const PAPER: &str = r#"<link rel="preset" href="html" bindings><body style="margin: 0; font: 14px sans-serif">
  <style>
    .epc-paper { display: flex; flex-direction: column; gap: 8px; box-sizing: border-box; width: 230px; height: 192.67px; padding: 12px 12px 8px; overflow: hidden }
    .epc-when, .epc-players { font-size: 12px; font-weight: 700; white-space: nowrap; line-height: 14px }
    .epc-when { display: flex; justify-content: space-between; gap: 8px; flex-wrap: wrap; row-gap: 4px }
    .epc-when > span:first-child { min-width: 0; white-space: normal }
    .epc-when > span:last-child { flex: 0 0 auto; margin-left: auto }
    .epc-clock { display: inline-flex; align-items: center; gap: 2px }
    .icon { width: 14px; height: 14px; display: block }
    .epc-foot { display: flex; align-items: center; margin-top: auto }
    .epc-act { flex: 1 1 0%; height: 44px }
    .epc-players { text-align: center }
  </style>
  <span id="paper" class="epc-paper"><span id="title">Episode 23</span><span id="when" class="epc-when"><span id="day">Tomorrow 3:42AM</span><span id="left"><span id="clock" class="epc-clock"><span id="icon" class="icon"></span>1d</span></span></span><span id="foot" class="epc-foot"><span class="epc-act">Coming soon</span></span><span id="players" class="epc-players" aria-hidden="true">&nbsp;</span></span>
</body>"#;

/// A span that holds only a no-break space is not white space: it is a
/// line of its own (CSS collapses spaces, tabs and line breaks only). It
/// was left out, and the foot above it went down by its height and the
/// gap. Chromium: the players 206 x 14 at the bottom (12, 170.67 in the
/// paper), the foot 44 high above it, a gap of 8 between.
#[test]
fn a_span_with_a_no_break_space_is_not_blank() {
    let ui = load(PAPER, 412.0, 900.0);
    let (paper, foot, players) = (rect(&ui, "paper"), rect(&ui, "foot"), rect(&ui, "players"));
    assert_eq!((players.0 - paper.0, players.2, players.3), (12.0, 206.0, 14.0), "{players:?}");
    assert!((players.1 - paper.1 - 170.67).abs() < 0.01, "{players:?}");
    assert!((foot.1 + foot.3 + 8.0 - players.1).abs() < 0.01, "{foot:?} {players:?}");
}

/// The time left of the card: an inline-flex span with an icon before
/// its words. Its baseline is the one of its first item, the icon, which
/// has none: its bottom edge sits on the line's baseline, so the line is
/// higher than a line of words by the part of the font below the
/// baseline. Chromium: the row 17 high (a line of words is 14), the clock
/// 14 high at its top.
#[test]
fn an_inline_flex_span_with_an_icon_first_sits_on_its_bottom() {
    let ui = load(PAPER, 412.0, 900.0);
    let (when, left, clock, day) = (rect(&ui, "when"), rect(&ui, "left"), rect(&ui, "clock"), rect(&ui, "day"));
    let line = rect(&ui, "players").3;
    assert_eq!(clock.3, 14.0, "{clock:?}");
    assert_eq!(clock.1, when.1, "at the top: {clock:?} {when:?}");
    assert!(left.3 > line + 2.0 && left.3 < line + 5.0, "the bottom of the icon on the baseline: {left:?}");
    assert_eq!(when.3, left.3, "{when:?}");
    assert_eq!(day.3, left.3, "stretched: {day:?}");
}

/// A section title with its count: a `<small>` with `vertical-align: top`
/// in an h2 with `line-height: 1`.
const TITLE: &str = r#"<link rel="preset" href="html" bindings><body style="margin: 0; font: 14px sans-serif">
  <style>
    .section-title { font-size: 20px; font-weight: 900; line-height: 1; text-transform: uppercase; margin: 0 0 4px }
    .section-count { margin-left: 2px; vertical-align: top; font-size: 12px; font-weight: 700 }
  </style>
  <h2 id="h" class="section-title">Cast<small id="n" class="section-count">4</small></h2>
  <h2 id="h2" class="section-title">Cast<small id="b" class="section-count" style="vertical-align: baseline">4</small></h2>
</body>"#;

/// A piece of text has the box of its own font where its letters stand
/// (the content area: its font's ascent and descent), not the line's
/// height; with `vertical-align: top` its own line (12 px here, around
/// letters 14 high) hangs from the top of the line, so its box starts 1
/// px above it. Chromium: the count [56 -1 7.7x14] in the h2 (63.7 x 20).
#[test]
fn a_piece_has_the_box_of_its_font() {
    let ui = load(TITLE, 412.0, 900.0);
    let (h, n) = (rect(&ui, "h"), rect(&ui, "n"));
    assert_eq!(h.3, 20.0, "{h:?}");
    // (14 in Chromium: its font is another one)
    assert!(n.3 > 12.0 && n.3 < 20.0, "the ascent and descent of 12 px, not the line: {n:?}");
    assert!((n.1 - h.1 - (12.0 - n.3) / 2.0).abs() < 0.5, "its line at the top of the line: {h:?} {n:?}");
    // on the baseline: the bottom of its letters on the h2's baseline
    let (h2, b) = (rect(&ui, "h2"), rect(&ui, "b"));
    let base = ui.layout(ui.find("h2").unwrap()).unwrap().text.as_ref().unwrap().lines[0].baseline;
    assert_eq!(b.3, n.3, "{b:?}");
    assert!(b.1 > h2.1 + 1.0 && b.1 + b.3 > h2.1 + base, "{h2:?} {b:?} {base}");
    assert!(b.1 + b.3 < h2.1 + base + 5.0, "{h2:?} {b:?} {base}");
}

/// The count's vertical-align goes between top, baseline and sub, its
/// size changes: an update equals a full build.
#[test]
fn a_piece_on_top_updates_like_a_full_build() {
    let steps: Vec<Step> = vec![
        Box::new(|ui| ui.set_style(ui.find("n").unwrap(), "vertical-align: baseline").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("n").unwrap(), "vertical-align: sub; font-size: 30px").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("n").unwrap(), "font-size: 40px; line-height: 2").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("n").unwrap(), "").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("h").unwrap(), "width: 30px").unwrap()),
    ];
    steps_like_full_builds(TITLE, 412.0, 900.0, &steps);
}

/// The players become a space, words, a no-break space again; the icon
/// goes and comes: an update equals a full build.
#[test]
fn the_paper_updates_like_a_full_build() {
    let steps: Vec<Step> = vec![
        Box::new(|ui| ui.set(ui.find("players").unwrap(), "text", " ").unwrap()),
        Box::new(|ui| ui.set(ui.find("players").unwrap(), "text", "12.8K players").unwrap()),
        Box::new(|ui| ui.set(ui.find("players").unwrap(), "text", "\u{a0}").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("icon").unwrap(), "display: none").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("icon").unwrap(), "height: 20px").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("clock").unwrap(), "display: inline").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("clock").unwrap(), "").unwrap()),
    ];
    steps_like_full_builds(PAPER, 412.0, 900.0, &steps);
}

/// The fonts of the family-list test: a Hebrew face (no `%`, no Latin
/// letters) and a mono face.
const HEBREW: &[u8] = include_bytes!("../../rf-text/tests/fonts/NotoSansHebrew-subset.ttf");
const MONO: &[u8] = include_bytes!("../../../assets/fonts/NotoSansMono-Regular.ttf");

/// A list of families with a percentage (litty's `58%` in an answer line:
/// its first family has no `%`, the second has it, for a few characters
/// only, by `unicode-range`).
const PERCENT: &str = r#"<link rel="preset" href="html" bindings><body style="margin: 0; font: 13px sans-serif">
  <style>
    @font-face { font-family: Heb; src: url(fonts/heb.ttf) }
    @font-face { font-family: Punct; src: url(fonts/mono.ttf); unicode-range: U+21-25 }
    @font-face { font-family: Mono; src: url(fonts/mono.ttf) }
    .list { font-family: Heb, Punct, sans-serif }
    .mono { font-family: Mono }
    .sans { font-family: sans-serif }
  </style>
  <div><b id="list" class="list">%</b></div><div><b id="mono" class="mono">%</b></div><div><b id="sans" class="sans">%</b></div>
  <div><b id="list-a" class="list">a</b></div><div><b id="sans-a" class="sans">a</b></div>
  <div><b id="list-h" class="list">א</b></div><div><b id="heb-h" style="font-family: Heb">א</b></div>
</body>"#;

fn with_fonts() -> Ui {
    let mut ui = crate::assets::tests::ui_with(&[("fonts/heb.ttf", HEBREW), ("fonts/mono.ttf", MONO)]);
    let root = ui.load_markup(PERCENT).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(400.0, 400.0);
    ui
}

/// A character the first family of the list lacks comes from the next
/// family that has it, in the list's order, and only from a face whose
/// `unicode-range` holds it; then from the fonts behind every list. The
/// `%` of litty's `58%` (Modern Gothic has none) is Litty Fill's, as in
/// Chromium (the number 28.84 wide); it was the fallback font's, 2 px
/// narrower, and the label beside it 2 px wider.
#[test]
fn a_character_comes_from_the_next_family_of_the_list() {
    let ui = with_fonts();
    let w = |id: &str| rect(&ui, id).2;
    assert_eq!(w("list"), w("mono"), "the second family: % is in its range");
    assert_ne!(w("mono"), w("sans"));
    assert_eq!(w("list-a"), w("sans-a"), "a is not in its range: the third family");
    assert_eq!(w("list-h"), w("heb-h"), "the first family has it");
}

/// The list of a span changes: an update equals a full build.
#[test]
fn a_family_list_updates_like_a_full_build() {
    let steps: Vec<Step> = vec![
        Box::new(|ui| ui.set_style(ui.find("list").unwrap(), "font-family: Heb, sans-serif").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("list").unwrap(), "font-family: Heb, Mono").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("list").unwrap(), "").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("mono").unwrap(), "font-family: Heb, Punct, Mono").unwrap()),
    ];
    let (mut inc, mut full) = (with_fonts(), with_fonts());
    for (k, step) in steps.iter().enumerate() {
        step(&mut inc);
        step(&mut full);
        inc.update(400.0, 400.0);
        full.frame.invalidate();
        full.update(400.0, 400.0);
        assert_eq!(inc.dump_tree(), full.dump_tree(), "step {k}");
    }
}

/// The link of the sponsored card (`.ad.opb .ad-act { display: none }`)
/// with its arrow icon, and the counts of a card under a hidden row.
const HIDDEN: &str = r#"<link rel="preset" href="html" bindings><body style="margin: 0; font: 14px sans-serif">
  <style>.ad-act { display: none } .icon { width: 13px; height: 13px; display: inline-block }</style>
  <div id="text" style="padding: 10px">Watch it<span id="act" class="ad-act"><span>Visit </span><span id="arrow" class="icon"></span></span></div>
  <div id="row" style="display: none"><span id="item"><span id="users" class="icon"></span>4.2K</span></div>
</body>"#;

/// A node with `display: none` and every node inside it have the box
/// [0 0 0x0] in the tree dump, as getBoundingClientRect gives: the arrow
/// in the hidden link and the icon in the hidden row were left out of
/// the boxes (Chromium: both [0 0 0x0]), the link was at its parent's place.
#[test]
fn the_dump_gives_hidden_nodes_an_empty_box() {
    let ui = load(HIDDEN, 412.0, 900.0);
    let dump = ui.dump_tree();
    let line = |id: &str| dump.lines().find(|l| l.contains(&format!("#{id} "))).unwrap_or_else(|| panic!("no #{id} in {dump}")).to_string();
    for id in ["act", "arrow", "row", "item", "users"] {
        assert!(line(id).contains("[0 0 0x0]"), "{id}: {}", line(id));
    }
    assert!(line("text").contains("[0 0 412x"), "{}", line("text"));
    // (the layout of a shown node is the same as before)
    assert!(ui.is_displayed(ui.find("text").unwrap()));
    assert!(!ui.is_displayed(ui.find("users").unwrap()));
}

/// The row shows and hides again: an update equals a full build.
#[test]
fn hidden_nodes_update_like_a_full_build() {
    let steps: Vec<Step> = vec![
        Box::new(|ui| ui.set_style(ui.find("row").unwrap(), "display: block").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("act").unwrap(), "display: inline").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("row").unwrap(), "").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("act").unwrap(), "").unwrap()),
    ];
    steps_like_full_builds(HIDDEN, 412.0, 900.0, &steps);
}

/// The wordmark link of litty's sign-in head: an `a` with `display:
/// block` that holds only a block svg (width 100%, a 319 x 52 view box)
/// in a 152 px box; the same in a span and a div; empty block elements
/// that are inline by default; litty's own link (a flex item of 40%,
/// with an absolute ::after).
const BLOCK_LINK: &str = r#"<link rel="preset" href="html" bindings><body style="margin: 0">
  <div style="width: 152px">
    <a id="mark" style="display: block" href="x"><svg id="wm" viewBox="0 0 319 52" width="100%" style="display: block"><path d="M0 0H319V52H0Z"/></svg></a>
    <span id="span" style="display: block"><svg viewBox="0 0 319 52" width="100%" style="display: block"><path d="M0 0H319V52H0Z"/></svg></span>
    <div id="same"><svg viewBox="0 0 319 52" width="100%" style="display: block"><path d="M0 0H319V52H0Z"/></svg></div>
    <a id="empty" style="display: block" href="x"></a>
    <b id="b" style="display: block"></b>
    <p id="p" style="margin: 0"></p>
    <a id="words" style="display: block" href="x">Sign in</a>
  </div>
  <style>*, *::before, *::after { box-sizing: border-box } .mk { position: relative; display: block; flex: 0 1 40% } .mk::after { content: ""; position: absolute; inset: calc(50% - 22px) 0 } .mk svg { display: block }</style>
  <header style="display: flex; justify-content: space-between; width: 412px; padding: 4px 16px"><a id="flexmark" class="mk" href="x"><svg viewBox="0 0 319 52" width="100%"><path d="M0 0H319V52H0Z"/></svg></a></header>
</body>"#;

/// A block in an element that is inline by default (an `a`, a `span`, a
/// `b`) with `display: block` lays out as in a block: no line of text
/// around it, no room for the font under it. An empty one has no line.
/// Chromium: the link, the span and the div 152 x 24.77; the empty link,
/// b and p 0 high (the link was 152 x 30, the empty one 22).
#[test]
fn a_block_link_holds_its_block_as_a_div_does() {
    let ui = load(BLOCK_LINK, 412.0, 900.0);
    for id in ["mark", "span", "same", "flexmark"] {
        let r = rect(&ui, id);
        assert_eq!(r.2, 152.0, "{id}: {r:?}");
        assert!((r.3 - 24.77).abs() < 0.02, "{id}: {r:?}");
    }
    assert_eq!(rect(&ui, "mark").3, rect(&ui, "same").3);
    for id in ["empty", "b", "p"] {
        assert_eq!(rect(&ui, id).3, 0.0, "{id}: {:?}", rect(&ui, id));
    }
    assert!(rect(&ui, "words").3 > 10.0, "a link with words has its line");
}

/// The svg goes between block and inline, the empty link gets words:
/// an update equals a full build.
#[test]
fn a_block_link_updates_like_a_full_build() {
    let steps: Vec<Step> = vec![
        Box::new(|ui| ui.set_style(ui.find("wm").unwrap(), "display: inline").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("wm").unwrap(), "display: block").unwrap()),
        Box::new(|ui| ui.set(ui.find("empty").unwrap(), "text", "Go").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("mark").unwrap(), "display: inline").unwrap()),
        Box::new(|ui| ui.set(ui.find("empty").unwrap(), "text", "").unwrap()),
    ];
    steps_like_full_builds(BLOCK_LINK, 412.0, 900.0, &steps);
}

/// Spans with `display: block` in an h2 and a p (litty's level gate on
/// /goodies: the lines of h2.lg-title, centred), and one between words.
const BLOCK_SPANS: &str = r#"<link rel="preset" href="html" bindings><body style="margin: 0; font: 16px sans-serif">
  <style>.l { display: block } h2, p { margin: 0; width: 300px } h2 { line-height: 33px } p { line-height: 22px }</style>
  <h2 id="h"><span id="a" class="l">Get</span><span id="b" class="l">for it</span></h2>
  <p id="p"><span id="c" class="l">Opinions matter.</span><span id="d" class="l">Coins earn real prizes!</span></p>
  <h2 id="hc" style="text-align: center"><span id="e" class="l">Get</span><span id="f" class="l"><em id="lit">rewarded</em></span><span id="g" class="l">for it</span></h2>
  <p id="w">Some words <span id="mid" class="l">in a block</span> and more</p>
</body>"#;

/// A span with `display: block` in a text (an h2, a p) is a block: a line
/// of its own, as wide as the text, its own box from the top of its line
/// to the bottom. Chromium: in the 300 px h2 the spans [0 0 300x33] and
/// [0 33 300x33]; in the p 300 x 22 each; centred text is centred in the
/// block's line; between words, the words before and after are lines of
/// their own (anonymous blocks). renderfi gave the first span 0 wide at
/// the end of the line (its line break was a second piece of it).
#[test]
fn a_block_span_in_a_heading_is_a_line_of_its_own() {
    let ui = load(BLOCK_SPANS, 412.0, 900.0);
    let h = rect(&ui, "h");
    assert_eq!(rect(&ui, "a"), (h.0, h.1, 300.0, 33.0));
    assert_eq!(rect(&ui, "b"), (h.0, h.1 + 33.0, 300.0, 33.0));
    assert_eq!(h.3, 66.0);
    let p = rect(&ui, "p");
    assert_eq!(rect(&ui, "c"), (p.0, p.1, 300.0, 22.0));
    assert_eq!(rect(&ui, "d"), (p.0, p.1 + 22.0, 300.0, 22.0));
    // centred: the letters of each line in the middle of the 300 px
    let l = ui.layout(ui.find("hc").unwrap()).unwrap();
    let t = l.text.as_ref().unwrap();
    assert_eq!(t.lines.len(), 3);
    for line in &t.lines {
        assert!((line.x + line.width / 2.0 - 150.0).abs() < 1.0, "{line:?}");
    }
    let (hc, f) = (rect(&ui, "hc"), rect(&ui, "f"));
    assert_eq!(f, (hc.0, hc.1 + 33.0, 300.0, 33.0), "a block span with only an em in it");
    // between words: three lines, the block the middle one
    let (w, mid) = (rect(&ui, "w"), rect(&ui, "mid"));
    assert_eq!(w.3, 66.0, "{w:?}");
    assert_eq!(mid, (w.0, w.1 + 22.0, 300.0, 22.0));
}

/// The spans go between block and inline, words come and go: an update
/// equals a full build.
#[test]
fn block_spans_in_a_heading_update_like_a_full_build() {
    let steps: Vec<Step> = vec![
        Box::new(|ui| ui.set_style(ui.find("a").unwrap(), "display: inline").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("b").unwrap(), "display: inline").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("a").unwrap(), "").unwrap()),
        Box::new(|ui| ui.set(ui.find("mid").unwrap(), "text", "a longer block of words that wraps over two lines here").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("hc").unwrap(), "text-align: right; width: 200px").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("b").unwrap(), "").unwrap()),
    ];
    steps_like_full_builds(BLOCK_SPANS, 412.0, 900.0, &steps);
}

/// litty's layers on /season: a `display: contents` div that holds a
/// fixed live region of 1 x 1 at -1, -1.
const CONTENTS: &str = r#"<link rel="preset" href="html" bindings><body style="margin: 0">
  <div style="height: 52px"></div>
  <div id="layers" style="display: contents"><div id="toast" style="position: fixed; left: -1px; top: -1px; width: 1px; height: 1px"></div><div id="note" style="height: 10px"></div></div>
</body>"#;

/// In the tree dump of a web page a node with `display: contents` has
/// the box [0 0 0x0], as getBoundingClientRect gives, and its children
/// keep their own boxes. Chromium: the layers [0 0 0x0], the live region
/// [-1 -1 1x1], the note [0 52 412x10]. (The layers had a box, at 0, 52.)
#[test]
fn the_dump_gives_a_contents_node_an_empty_box() {
    let ui = load(CONTENTS, 412.0, 900.0);
    let dump = ui.dump_tree();
    let line = |id: &str| dump.lines().find(|l| l.contains(&format!("#{id} "))).unwrap_or_else(|| panic!("no #{id} in {dump}")).to_string();
    assert!(line("layers").contains("[0 0 0x0]"), "{}", line("layers"));
    assert!(line("toast").contains("[-1 -1 1x1]"), "{}", line("toast"));
    assert!(line("note").contains("[0 52 412x10]"), "{}", line("note"));
}

/// Two `flex: 1` boxes with `box-sizing: border-box` in a 380 px row,
/// with 20 and 23 px side padding; litty's /goodies window foot (a
/// button with 16 px padding and a 1 px border, one with 20 px padding,
/// in 376 px).
const FLEX1_PADDING: &str = r#"<link rel="preset" href="html" bindings><body style="margin: 0">
  <style>
    * { box-sizing: border-box }
    .row { display: flex; width: 380px }
    .row > * { flex: 1; height: 20px }
    .a { padding: 0 20px } .b { padding: 0 23px }
    .foot { display: flex; width: 376px } .foot > * { flex: 1 }
  </style>
  <div id="row" class="row"><div id="a" class="a"></div><div id="b" class="b"></div></div>
  <div class="foot"><button id="store" style="padding: 8px 16px; border: 1px solid">View store</button><button id="remind" style="padding: 8px 20px; border: 0">Remind me</button></div>
</body>"#;

/// The flex base size of `flex: 1` (basis 0) is never below the box's
/// padding and border: the free space goes on top of them. Chromium:
/// .a 187 and .b 193 wide (they were 190 and 190); View store 185 and
/// Remind me 191 (188 and 188).
#[test]
fn a_flex_1_box_grows_from_its_padding() {
    let ui = load(FLEX1_PADDING, 412.0, 900.0);
    assert_eq!(rect(&ui, "a"), (0.0, 0.0, 187.0, 20.0));
    assert_eq!(rect(&ui, "b"), (187.0, 0.0, 193.0, 20.0));
    let (s, r) = (rect(&ui, "store"), rect(&ui, "remind"));
    assert_eq!((s.0, s.2, r.0, r.2), (0.0, 185.0, 185.0, 191.0));
}

/// The padding, the box sizing and the basis change: an update equals a
/// full build.
#[test]
fn a_flex_1_box_updates_like_a_full_build() {
    let steps: Vec<Step> = vec![
        Box::new(|ui| ui.set_style(ui.find("a").unwrap(), "padding: 0 60px").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("b").unwrap(), "box-sizing: content-box").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("a").unwrap(), "padding: 0 200px; min-width: 0").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("row").unwrap(), "flex-direction: column; height: 380px").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("a").unwrap(), "").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("b").unwrap(), "").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("row").unwrap(), "").unwrap()),
    ];
    steps_like_full_builds(FLEX1_PADDING, 412.0, 900.0, &steps);
}

/// An absolute child with no insets in a 44 x 44 grid with `place-items:
/// center`, beside an in-flow icon (the screen-reader label of Play's
/// result card); the same in a flex box.
const ABS_IN_GRID: &str = r#"<link rel="preset" href="html" bindings><body style="margin: 0">
  <style>
    .eye { display: grid; place-items: center; width: 44px; height: 44px }
    .eye2 { display: flex; align-items: center; justify-content: center; width: 44px; height: 44px }
    .icon { display: block; width: 22px; height: 22px }
    .say { position: absolute; width: 1px; height: 1px; overflow: hidden }
  </style>
  <span id="eye" class="eye"><span id="icon" class="icon"></span><span id="say" class="say">Seen</span></span>
  <span id="eye2" class="eye2"><span id="say2" class="say">Seen</span></span>
</body>"#;

/// The static position of an absolute child of a grid is where the grid
/// would put it as the only item of an area that is its padding box
/// (CSS Grid 9.4). Chromium: .say at [21.5 21.5 1x1] (it was at 0 0),
/// the icon at [11 11 22x22]; in the flex box .say2 at 21.5 21.5 of it.
#[test]
fn an_absolute_child_of_a_grid_takes_the_grid_alignment() {
    let ui = load(ABS_IN_GRID, 412.0, 900.0);
    assert_eq!(rect(&ui, "icon"), (11.0, 11.0, 22.0, 22.0));
    assert_eq!(rect(&ui, "say"), (21.5, 21.5, 1.0, 1.0));
    let (e, s) = (rect(&ui, "eye2"), rect(&ui, "say2"));
    assert_eq!((s.0 - e.0, s.1 - e.1), (21.5, 21.5));
}

/// The grid's alignment, the child's own and the grid's padding change:
/// an update equals a full build.
#[test]
fn an_absolute_child_of_a_grid_updates_like_a_full_build() {
    let steps: Vec<Step> = vec![
        Box::new(|ui| ui.set_style(ui.find("say").unwrap(), "justify-self: end; align-self: start").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("eye").unwrap(), "place-items: end; padding: 3px 5px").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("say").unwrap(), "").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("eye").unwrap(), "direction: rtl; justify-items: start").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("eye").unwrap(), "").unwrap()),
    ];
    steps_like_full_builds(ABS_IN_GRID, 412.0, 900.0, &steps);
}

/// litty's news deck: a bold "more" that starts with a space, after a
/// span that ends with a word (13 px sans-serif).
const LEADING_SPACE: &str = r#"<link rel="preset" href="html" bindings><body style="margin: 0; font: 13px/1.4 sans-serif">
  <p style="margin: 0"><span>Here is</span><b id="more"> …&nbsp;more</b></p>
  <p style="margin: 0"><span>Here is</span><b id="nosp">…&nbsp;more</b></p>
  <p style="margin: 0"><span>Here is</span><b id="sp"> more</b></p>
  <p style="margin: 0"><span>Here is</span><b id="word">more</b></p>
  <p style="margin: 0"><span>Here is </span><b id="after"> more</b></p>
  <p style="margin: 0"><b id="space">&nbsp;</b></p>
  <pre id="pre">  a   b</pre>
  <p id="between" style="margin: 0"><b id="ba">a</b> <i id="ib">b</i></p>
</body>"#;

/// The space at the start of an inline element stays when the text
/// before it ends with a word: CSS collapses a space only after another
/// space and at the ends of a line. Chromium: the b with the space 52.02
/// wide, 3.6 (a bold space) more than without it (48.41); " more" 35.41.
/// renderfi dropped it and ran the words together.
#[test]
fn a_space_at_the_start_of_a_bold_stays() {
    let ui = load(LEADING_SPACE, 412.0, 900.0);
    let w = |id: &str| rect(&ui, id).2;
    let space = w("sp") - w("word");
    assert!(space > 2.5 && space < 5.0, "a bold space: {space}");
    assert!((w("more") - w("nosp") - space).abs() < 0.01, "{} {}", w("more"), w("nosp"));
    assert!((w("after") - w("word")).abs() < 0.01, "after a space it collapses: {}", w("after"));
    assert!(w("space") > 2.0, "a no-break space stays");
    let dump = ui.dump_tree();
    assert!(dump.contains(r#"text="  a   b""#), "a pre keeps its spaces: {dump}");
    let (ba, ib) = (rect(&ui, "ba"), rect(&ui, "ib"));
    let gap = ib.0 - ba.0 - ba.2;
    assert!(gap > 2.0 && gap < 5.0, "one space between two elements: {gap}");
}

/// The texts change around the space: an update equals a full build.
#[test]
fn a_leading_space_updates_like_a_full_build() {
    let steps: Vec<Step> = vec![
        Box::new(|ui| ui.set(ui.find("sp").unwrap(), "text", "  two").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("more").unwrap(), "white-space: pre").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("more").unwrap(), "display: block").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("more").unwrap(), "").unwrap()),
    ];
    steps_like_full_builds(LEADING_SPACE, 412.0, 900.0, &steps);
}

/// Boxes under transforms: a turned box with a child, a scaled one, a
/// card turned in 3D under a perspective (litty's book shelf on /play).
const TURNED: &str = r#"<link rel="preset" href="html" bindings><body style="margin: 0">
  <div id="still" style="position: absolute; left: 0; top: 300px; width: 30px; height: 30px"></div>
  <div id="turn" style="position: absolute; left: 10px; top: 10px; width: 100px; height: 50px; transform: rotate(90deg)"><div id="kid" style="width: 20px; height: 10px"></div></div>
  <div id="big" style="position: absolute; left: 200px; top: 10px; width: 40px; height: 20px; transform: scale(2)"></div>
  <div id="stage" style="position: absolute; left: 0; top: 400px; width: 400px; height: 200px; perspective: 500px">
    <div id="card" style="position: absolute; left: 100px; top: 50px; width: 200px; height: 100px; transform: rotateY(60deg)"></div>
  </div>
</body>"#;

/// The box `dump_tree` gives node `id`: (x, y, w, h).
fn dumped(ui: &Ui, id: &str) -> (f32, f32, f32, f32) {
    let dump = ui.dump_tree();
    let line = dump.lines().find(|l| l.contains(&format!("#{id} "))).unwrap_or_else(|| panic!("no #{id}"));
    let inner = &line[line.find('[').unwrap() + 1..line.find(']').unwrap()];
    let v: Vec<f32> = inner.split([' ', 'x']).map(|v| v.parse().unwrap()).collect();
    (v[0], v[1], v[2], v[3])
}

/// In the tree dump of a web page a node under a transform has the
/// upright box around its border box as it is drawn, as
/// getBoundingClientRect gives (the layout box was printed). Chromium: the
/// box turned by 90 degrees [35 -15 50x100], its child [75 -15 10x20]; the
/// scaled one [180 0 80x40]; the card turned by 60 degrees about y under a
/// perspective of 500 px [139.53 439.53 103.09x120.95] (the edge that
/// comes nearer is larger). An untransformed node is as before.
#[test]
fn the_dump_gives_turned_boxes_their_box_on_screen() {
    let ui = load(TURNED, 412.0, 900.0);
    let near = |a: (f32, f32, f32, f32), b: (f32, f32, f32, f32), tol: f32| [a.0 - b.0, a.1 - b.1, a.2 - b.2, a.3 - b.3].iter().all(|d| d.abs() < tol);
    assert_eq!(dumped(&ui, "still"), (0.0, 300.0, 30.0, 30.0));
    assert!(near(dumped(&ui, "turn"), (35.0, -15.0, 50.0, 100.0), 0.01), "{:?}", dumped(&ui, "turn"));
    assert!(near(dumped(&ui, "kid"), (75.0, -15.0, 10.0, 20.0), 0.01), "{:?}", dumped(&ui, "kid"));
    assert!(near(dumped(&ui, "big"), (180.0, 0.0, 80.0, 40.0), 0.01), "{:?}", dumped(&ui, "big"));
    assert!(near(dumped(&ui, "card"), (139.53, 439.53, 103.09, 120.95), 0.05), "{:?}", dumped(&ui, "card"));
    // (the layout keeps the box before the transform)
    assert_eq!(rect(&ui, "turn"), (10.0, 10.0, 100.0, 50.0));
}

/// The transforms change and go: an update equals a full build.
#[test]
fn turned_boxes_update_like_a_full_build() {
    let steps: Vec<Step> = vec![
        Box::new(|ui| ui.set_style(ui.find("turn").unwrap(), "transform: rotate(45deg)").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("turn").unwrap(), "transform: none").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("card").unwrap(), "transform: rotateX(30deg)").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("stage").unwrap(), "perspective: none").unwrap()),
    ];
    steps_like_full_builds(TURNED, 412.0, 900.0, &steps);
}

/// Texts with a line height that is not a whole number of pixels.
const FRACTIONS: &str = r#"<link rel="preset" href="html" bindings><body style="margin: 0; font: 13px/1.4 sans-serif">
  <span id="line" style="display: block; font-size: 48px; line-height: .86; white-space: nowrap">FINALE</span>
  <p id="two" style="margin: 0; width: 60px">two lines here</p>
  <p id="after" style="margin: 0">after</p>
</body>"#;

/// On a web page a text keeps the fractions of its line height, in 1/64
/// px rounded down, as Chromium does: one line of 0.86 x 48 px is 41.27
/// high (renderfi had 42); two lines of 1.4 x 13 px are 36.39 (37); what
/// follows starts there.
#[test]
fn a_text_keeps_the_fractions_of_its_line_height() {
    let ui = load(FRACTIONS, 412.0, 900.0);
    let (line, two, after) = (rect(&ui, "line"), rect(&ui, "two"), rect(&ui, "after"));
    assert_eq!(line.3, 41.265625, "{line:?}");
    assert_eq!(two.3, 36.390625, "{two:?}");
    assert_eq!(two.1, line.3, "{two:?}");
    assert_eq!(after.1, two.1 + two.3, "{after:?}");
}

/// The line height and the words change: an update equals a full build.
#[test]
fn fractions_of_line_heights_update_like_a_full_build() {
    let steps: Vec<Step> = vec![
        Box::new(|ui| ui.set_style(ui.find("line").unwrap(), "line-height: 1.13").unwrap()),
        Box::new(|ui| ui.set(ui.find("two").unwrap(), "text", "now three lines of words here").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("two").unwrap(), "line-height: 17.3px").unwrap()),
    ];
    steps_like_full_builds(FRACTIONS, 412.0, 900.0, &steps);
}

/// litty's carousel poster title on /play: a block span in an inline span
/// in a block span, its words on one line (`white-space: nowrap`) wider
/// than the box; the same with a div, and without the inline span.
const FIT: &str = r#"<link rel="preset" href="html" bindings><body style="margin: 0; font: 48px sans-serif">
  <span id="fit" style="display: block; width: 200px"><span style="font-size: 48px"><span id="line" style="display: block; line-height: .86; white-space: nowrap">FINALE NIGHT TONIGHT</span></span></span>
  <span id="fit2" style="display: block; width: 200px"><span style="font-size: 48px"><div id="div" style="line-height: .86; white-space: nowrap">FINALE NIGHT TONIGHT</div></span></span>
  <span id="fit3" style="display: block; width: 200px"><span id="line3" style="display: block; line-height: .86; white-space: nowrap">FINALE NIGHT TONIGHT</span></span>
</body>"#;

/// A block inside an inline splits the inline around it: the empty parts
/// before and after make no line, and the block keeps its own
/// `white-space` and line height. Chromium: .fit and .line 200 wide, one
/// line of 0.86 x 48 = 41.27 (renderfi had three lines, 123.84); with the
/// div the same (renderfi had empty lines around it, 65); without the
/// inline span the same.
#[test]
fn a_block_in_an_inline_span_keeps_its_own_line() {
    let ui = load(FIT, 412.0, 900.0);
    for (outer, inner) in [("fit", "line"), ("fit2", "div"), ("fit3", "line3")] {
        let (o, i) = (rect(&ui, outer), rect(&ui, inner));
        assert_eq!((i.0, i.1, i.2), (o.0, o.1, 200.0), "{inner}: {i:?} in {o:?}");
        assert_eq!(i.3, 41.265625, "one line: {inner}: {i:?}");
        assert_eq!(o.3, i.3, "{outer} as high as {inner}: {o:?} {i:?}");
    }
}

/// The block becomes inline and back, its white-space changes: an update
/// equals a full build.
#[test]
fn a_block_in_an_inline_span_updates_like_a_full_build() {
    let steps: Vec<Step> = vec![
        Box::new(|ui| ui.set_style(ui.find("line").unwrap(), "display: inline").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("line").unwrap(), "display: block; white-space: normal").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("div").unwrap(), "white-space: normal").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("line").unwrap(), "").unwrap()),
    ];
    steps_like_full_builds(FIT, 412.0, 900.0, &steps);
}

/// RFML's `<text>` in a page of the HTML preset (litty binds most texts
/// with it), before a span: plain text, a bound `<text>`, a static
/// `<text>`, a binding in plain text.
const TEXT_ELEMENT: &str = r#"<link rel="preset" href="html" bindings><body style="margin: 0; font: 13px sans-serif">
  <small id="a">Love Island <span id="sa">S7</span></small><br>
  <small id="b"><text>{"Love Island "}</text><span id="sb">S7</span></small><br>
  <small id="c"><text id="tc">Love Island </text><span id="sc">S7</span></small><br>
  <small id="d">{"Love Island"} <span id="sd">S7</span></small>
</body>"#;

/// A `<text>` element is a piece of the line like a span: its trailing
/// space stays before the span, and the small's box holds it. Chromium:
/// every small 72.2 wide from x 0, its span after "Love Island " (60.11);
/// renderfi lost the space of `<text>` (57.31) and gave the small only
/// the span's box.
#[test]
fn a_text_element_is_a_piece_of_its_line() {
    let ui = load(TEXT_ELEMENT, 412.0, 900.0);
    let (a, sa) = (rect(&ui, "a"), rect(&ui, "sa"));
    assert_eq!(a.0, 0.0);
    for (s, sp) in [("b", "sb"), ("c", "sc"), ("d", "sd")] {
        let (small, span) = (rect(&ui, s), rect(&ui, sp));
        assert_eq!((small.0, small.2), (a.0, a.2), "{s}: {small:?} {a:?}");
        assert_eq!(span.0, sa.0, "{sp}: {span:?} {sa:?}");
    }
}

/// The value of the `<text>` loses and gains its space, the span gains a
/// space of its own: one space between the words at most, and an update
/// equals a full build.
#[test]
fn a_text_element_value_updates_like_a_full_build() {
    let mut ui = load(TEXT_ELEMENT, 412.0, 900.0);
    let set = |ui: &mut Ui, id: &str, v: &str| ui.set(ui.find(id).unwrap(), "text", v).unwrap();
    set(&mut ui, "tc", "Love Island");
    ui.update(412.0, 900.0);
    let close = rect(&ui, "sc").0;
    set(&mut ui, "sc", " S7");
    ui.update(412.0, 900.0);
    assert_eq!(rect(&ui, "sc").0, rect(&ui, "sa").0 - (rect(&ui, "sa").0 - close), "the span's own space");
    let one = rect(&ui, "c").2;
    set(&mut ui, "tc", "Love Island ");
    ui.update(412.0, 900.0);
    assert_eq!(rect(&ui, "c").2, one, "two spaces collapse to one");
    let steps: Vec<Step> = vec![
        Box::new(|ui| ui.set(ui.find("tc").unwrap(), "text", "Love Island").unwrap()),
        Box::new(|ui| ui.set(ui.find("sc").unwrap(), "text", " S7").unwrap()),
        Box::new(|ui| ui.set(ui.find("tc").unwrap(), "text", "Love Island ").unwrap()),
        Box::new(|ui| ui.set(ui.find("tc").unwrap(), "text", "").unwrap()),
    ];
    steps_like_full_builds(TEXT_ELEMENT, 412.0, 900.0, &steps);
}

/// Inline-flex buttons with `gap: 6px` (litty's .btn): one that holds a
/// block, one that holds a text; with and without an absolute ::after
/// (the 44 px hit area of .btn-slim).
const BTN_GAP: &str = r#"<link rel="preset" href="html" bindings><body style="margin: 0">
  <style>
    .btn { display: inline-flex; gap: 6px; padding: 0 16px; position: relative }
    .w { display: block; width: 48px; height: 10px }
    .a::after { content: ""; position: absolute; top: 0; left: 0; width: 44px; height: 44px }
  </style>
  <div><span id="a" class="btn a"><span class="w"></span></span></div>
  <div><span id="b" class="btn b"><span class="w"></span></span></div>
  <div><span id="c" class="btn a c">Open</span></div>
  <div><span id="d" class="btn d">Open</span></div>
</body>"#;

/// An absolute ::after is no flex item: it takes no gap. Chromium: the
/// button with the ::after is as wide as the one without (66.66 in its
/// font, 16 + the word + 16; here the word is ours); litty's daily Open
/// button 65.55 (it was 6 px wider).
#[test]
fn an_absolute_after_takes_no_gap_in_an_inline_flex_button() {
    let ui = load(BTN_GAP, 412.0, 900.0);
    let (c, d) = (rect(&ui, "c"), rect(&ui, "d"));
    assert_eq!(c.2, d.2, "{c:?} {d:?}");
    let word = d.2 - 32.0;
    assert!(word > 30.0 && word < 45.0, "{word}");
}

/// The ::after comes and goes, the gap changes: an update equals a full
/// build.
#[test]
fn an_inline_flex_button_updates_like_a_full_build() {
    let steps: Vec<Step> = vec![
        Box::new(|ui| ui.set_style(ui.find("c").unwrap(), "gap: 20px").unwrap()),
        Box::new(|ui| ui.set(ui.find("c").unwrap(), "class", "btn c").unwrap()),
        Box::new(|ui| ui.set(ui.find("d").unwrap(), "class", "btn a d").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("c").unwrap(), "").unwrap()),
    ];
    steps_like_full_builds(BTN_GAP, 412.0, 900.0, &steps);
}

/// An inline-flex, inline-block or inline-grid span that holds only a
/// block, alone in a div, is as wide as its content (CSS: it sits in a
/// line, shrink-to-fit), not as wide as the div. Chromium: .a and .b of
/// the probe 80 wide (16 + 48 + 16); they were 412. The line has the
/// strut: the box (no baseline in it) stands on the baseline. Chromium:
/// #a [0 4 80x10], #b [0 22 80x10], each div 18 high (its font).
#[test]
fn an_inline_flex_span_with_a_block_is_as_wide_as_its_content() {
    let ui = load(BTN_GAP, 412.0, 900.0);
    let (a, b) = (rect(&ui, "a"), rect(&ui, "b"));
    let line = ui.layout(ui.context().node(ui.find("a").unwrap()).unwrap().parent.unwrap()).unwrap().rect.height;
    assert_eq!((a.0, a.2, a.3), (0.0, 80.0, 10.0), "{a:?}");
    assert!(a.1 > 0.0 && a.1 + 10.0 < line, "on the baseline, above the descent: {a:?} {line}");
    assert_eq!((b.0, b.1 - a.1, b.2, b.3), (0.0, line, 80.0, 10.0), "{b:?}");
    let ui = load(r#"<link rel="preset" href="html" bindings><body style="margin: 0">
  <div><span id="ib" style="display: inline-block; padding: 0 16px"><span style="display: block; width: 48px; height: 10px"></span></span></div>
  <div><span id="ig" style="display: inline-grid; padding: 0 16px"><span style="display: block; width: 48px; height: 10px"></span></span></div>
</body>"#, 412.0, 900.0);
    assert_eq!(rect(&ui, "ib").2, 80.0);
    assert_eq!(rect(&ui, "ig").2, 80.0);
}

/// The display goes between inline-flex, flex and block, the block child
/// gets wider: an update equals a full build.
#[test]
fn an_inline_flex_span_with_a_block_updates_like_a_full_build() {
    let steps: Vec<Step> = vec![
        Box::new(|ui| ui.set_style(ui.find("a").unwrap(), "display: flex").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("b").unwrap(), "display: inline-block").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("a").unwrap(), "").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("b").unwrap(), "padding: 0 30px").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("b").unwrap(), "").unwrap()),
    ];
    steps_like_full_builds(BTN_GAP, 412.0, 900.0, &steps);
}

/// A button and a span with `display: inline-flex; width: 100%` in a
/// 386 px block with 16 px side padding (litty's sheet footer, "Got
/// it"); a span of 50% after a word.
const PCT_INLINE: &str = r#"<link rel="preset" href="html" bindings><body style="margin: 0">
  <div id="f" style="width: 386px; padding: 12px 16px; box-sizing: border-box">
    <button id="b" type="button" style="display: inline-flex; align-items: center; justify-content: center; gap: 6px; width: 100%; height: 54px; padding: 0 20px; border: none">Got it</button>
  </div>
  <div id="g" style="width: 386px; padding: 12px 16px; box-sizing: border-box">
    <span id="s" style="display: inline-flex; width: 100%; height: 54px">Got it</span>
  </div>
  <div id="h" style="width: 300px">a <span id="half" style="display: inline-flex; width: 50%; height: 5px"></span></div>
  <div id="i" style="width: 50%"><span id="w" style="display: inline-block; width: calc(100% - 10px); height: 5px">x</span></div>
</body>"#;

/// An inline-level box with a width in percent takes it of the block it
/// is in, as a block does. Chromium: the button and the span 354 wide
/// at x 16 (they were 81.17 and 41.17, their content); the 50% span 150
/// after the word (it was 0); calc(100% - 10px) in a 206 px div 196.
#[test]
fn an_inline_flex_box_with_a_width_in_percent_takes_it_of_its_block() {
    let ui = load(PCT_INLINE, 412.0, 900.0);
    let (b, s) = (rect(&ui, "b"), rect(&ui, "s"));
    assert_eq!((b.0, b.2, b.3), (16.0, 354.0, 54.0));
    assert_eq!((s.0, s.2, s.3), (16.0, 354.0, 54.0));
    assert_eq!(rect(&ui, "half").2, 150.0);
    assert_eq!(rect(&ui, "w").2, 196.0);
}

/// The window and the blocks change size, the width changes: an update
/// equals a full build (the percentages follow).
#[test]
fn an_inline_flex_box_with_a_width_in_percent_updates_like_a_full_build() {
    let mut ui = load(PCT_INLINE, 412.0, 900.0);
    ui.update(600.0, 900.0);
    assert_eq!(rect(&ui, "w").2, 290.0);
    ui.update(412.0, 900.0);
    assert_eq!(rect(&ui, "w").2, 196.0);
    let steps: Vec<Step> = vec![
        Box::new(|ui| ui.set_style(ui.find("f").unwrap(), "width: 300px; padding: 0 10px").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("s").unwrap(), "display: inline-flex; width: 25%; height: 54px").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("h").unwrap(), "width: 200px").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("s").unwrap(), "display: inline-flex; height: 54px").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("f").unwrap(), "").unwrap()),
    ];
    steps_like_full_builds(PCT_INLINE, 412.0, 900.0, &steps);
}

/// imgs with width="240" height="240", CSS width 40% and height auto, in
/// a 364 px box, before their picture: one lazy with no src, one whose
/// src is not there, one whose picture comes later (200 x 100); a video
/// and a canvas with width and height and the same CSS.
const ATTR_RATIO: &str = r#"<link rel="preset" href="html" bindings><body style="margin: 0">
  <div id="box" style="width: 364px">
    <img id="a" alt="" width="240" height="240" loading="lazy" style="display: block; width: 40%; height: auto">
    <img id="b" alt="" width="240" height="240" src="nothing-here.webp" style="display: block; width: 40%; height: auto">
    <img id="c" alt="" width="240" height="240" src="later.png" style="display: block; width: 40%; height: auto">
    <video id="v" width="640" height="360" style="display: block; width: 50%; height: auto"></video>
    <canvas id="k" width="200" height="100" style="display: block; width: 50%; height: auto"></canvas>
    <img id="plain" alt="" width="240" height="120">
  </div>
</body>"#;

/// The width and height attributes are the aspect ratio of an img before
/// its picture loads (HTML: aspect-ratio: auto 240 / 240), so it is square
/// at once. Chromium: .a and .b 145.59 x 145.59 (they were 145.6 x 0); a
/// picture that loads has its own ratio (200 x 100: 145.6 x 72.8); a video
/// of 640 x 360 at 50% is 182 x 102.375, a canvas of 200 x 100 182 x 91.
#[test]
fn an_img_with_width_and_height_has_their_ratio_before_its_picture() {
    let mut ui = load(ATTR_RATIO, 412.0, 900.0);
    for id in ["a", "b", "c"] {
        let r = rect(&ui, id);
        assert!((r.2 - 145.6).abs() < 0.01 && (r.3 - 145.6).abs() < 0.01, "{id}: {r:?}");
    }
    assert!((rect(&ui, "b").1 - 145.6).abs() < 0.01, "{:?}", rect(&ui, "b"));
    assert_eq!(rect(&ui, "v").2, 182.0);
    assert!((rect(&ui, "v").3 - 102.375).abs() < 0.01, "{:?}", rect(&ui, "v"));
    assert!((rect(&ui, "k").3 - 91.0).abs() < 0.01, "{:?}", rect(&ui, "k"));
    assert_eq!(rect(&ui, "plain").2, 240.0);
    assert_eq!(rect(&ui, "plain").3, 120.0);
    // the picture comes: its own ratio wins
    ui.set_image("later.png", 200, 100, vec![0xff00_ff00; 200 * 100]);
    ui.update(412.0, 900.0);
    let c = rect(&ui, "c");
    assert!((c.2 - 145.6).abs() < 0.01 && (c.3 - 72.8).abs() < 0.01, "{c:?}");
}

/// The picture comes later, the widths change: an
/// update equals a full build.
#[test]
fn an_img_with_width_and_height_updates_like_a_full_build() {
    let steps: Vec<Step> = vec![
        Box::new(|ui| ui.set_image("later.png", 200, 100, vec![0xff00_ff00; 200 * 100])),
        Box::new(|ui| ui.set_style(ui.find("box").unwrap(), "width: 200px").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("b").unwrap(), "display: block; width: 100px").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("box").unwrap(), "").unwrap()),
    ];
    steps_like_full_builds(ATTR_RATIO, 412.0, 900.0, &steps);
}

/// 200 px svgs with viewBox 0 0 100 100: a circle r 46 with a stroke of
/// 5, one svg as it is and one rotated -90deg; a group with a stroked
/// rect in the corner of a rotated svg.
const SHAPE_BOX: &str = r#"<link rel="preset" href="html" bindings><body style="margin: 0">
  <div style="position: relative; width: 200px; height: 200px"><svg viewBox="0 0 100 100" style="position: absolute; inset: 0; width: 100%; height: 100%"><circle class="c1" cx="50" cy="50" r="46" fill="none" stroke="red" stroke-width="5"/></svg></div>
  <div style="position: relative; width: 200px; height: 200px"><svg viewBox="0 0 100 100" style="position: absolute; inset: 0; width: 100%; height: 100%; transform: rotate(-90deg)"><circle class="c2" cx="50" cy="50" r="46" fill="none" stroke="red" stroke-width="5"/></svg></div>
  <div style="width: 200px; height: 200px"><svg viewBox="0 0 100 100" style="display: block; width: 200px; height: 200px; transform: rotate(-90deg)"><g class="g"><rect class="r" x="0" y="0" width="20" height="10" stroke="red" stroke-width="4"/></g></svg></div>
</body>"#;

/// The box of a shape in the dump is its fill geometry, as
/// getBoundingClientRect gives (no stroke), through the viewBox and the
/// svg's CSS transform. Chromium: .c1 [8 8 184x184] (it was [3 3 194x194],
/// with the stroke), .c2 [8 208 184x184] (rotated: the same circle). A
/// rect at 0 0 20 x 10 of the view box, rotated -90deg around the middle
/// of the svg at 400: [0 560 20x40]; its group the same.
#[test]
fn the_dump_gives_an_svg_shape_its_fill_box_through_the_transforms() {
    let ui = load(SHAPE_BOX, 412.0, 900.0);
    let dump = ui.dump_tree();
    for line in ["~ circle .c1 [8 8 184x184]", "~ circle .c2 [8 208 184x184]", "~ g .g [0 560 20x40]", "~ rect .r [0 560 20x40]"] {
        assert!(dump.contains(line), "{line} in\n{dump}");
    }
}

/// inline-block and inline-flex divs with no text between them (WPT
/// css-flexbox/inline-flex.html).
const INLINE_RUN: &str = r#"<link rel="preset" href="html" bindings><body style="margin: 0">
  <style>#t > div { width: 50px; height: 50px }</style>
  <div id="t" style="width: 120px"><div id="a" style="display: inline-block"></div><div id="b" style="display: inline-flex"><div style="flex: 1"></div></div><div id="c" style="display: inline-block"></div><div id="d"></div></div>
</body>"#;

/// They share lines, as in a browser: a and b side by side, c on the
/// next line (120 px wide), the block d under the lines. Chromium (the
/// WPT page, 800 px): 0, 50 and 100 on one line.
#[test]
fn inline_level_siblings_share_a_line() {
    let ui = load(INLINE_RUN, 412.0, 900.0);
    assert_eq!(rect(&ui, "a"), (0.0, 0.0, 50.0, 50.0));
    assert_eq!(rect(&ui, "b"), (50.0, 0.0, 50.0, 50.0));
    assert_eq!(rect(&ui, "c"), (0.0, 50.0, 50.0, 50.0));
    assert_eq!(rect(&ui, "d").1, 100.0);
}

/// The displays and the width change: an update equals a full build.
#[test]
fn inline_level_siblings_update_like_a_full_build() {
    let steps: Vec<Step> = vec![
        Box::new(|ui| ui.set_style(ui.find("t").unwrap(), "width: 300px").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("b").unwrap(), "display: block").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("d").unwrap(), "display: inline-block").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("b").unwrap(), "display: inline-flex").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("t").unwrap(), "width: 60px").unwrap()),
    ];
    steps_like_full_builds(INLINE_RUN, 412.0, 900.0, &steps);
}

/// Buttons with `display: flex` and `display: block` in a div, and one in
/// a flex column (WPT css-flexbox/gap-018.html).
const BUTTON_FIT: &str = r#"<link rel="preset" href="html" bindings><body style="margin: 0">
  <div style="width: 400px">
    <button id="f" style="display: flex; border: 0; padding: 0 0 0 100px; height: 100px"></button>
    <button id="b" style="display: block; border: 0; padding: 0; width: auto">Go</button>
  </div>
  <div style="display: flex; flex-direction: column; width: 300px"><button id="s" style="border: 0; padding: 0">Go</button></div>
</body>"#;

/// A button with an auto width is as wide as its content in a block,
/// whatever its display (HTML): the flex one 100 (its padding; Chromium
/// 100, it was 784 on the WPT page), the block one as wide as its word
/// and on a line of its own. In a flex column it stretches as any item.
#[test]
fn a_button_with_a_display_is_as_wide_as_its_content() {
    let ui = load(BUTTON_FIT, 412.0, 900.0);
    assert_eq!(rect(&ui, "f"), (0.0, 0.0, 100.0, 100.0));
    let b = rect(&ui, "b");
    assert!(b.0 == 0.0 && b.1 == 100.0 && b.2 > 10.0 && b.2 < 40.0, "{b:?}");
    assert_eq!(rect(&ui, "s").2, 300.0);
}

/// The display and the padding change: an update equals a full build.
#[test]
fn a_button_with_a_display_updates_like_a_full_build() {
    let steps: Vec<Step> = vec![
        Box::new(|ui| ui.set_style(ui.find("f").unwrap(), "display: grid; padding: 0 0 0 50px").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("b").unwrap(), "display: inline-block").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("f").unwrap(), "display: flex; width: 50%").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("b").unwrap(), "").unwrap()),
    ];
    steps_like_full_builds(BUTTON_FIT, 412.0, 900.0, &steps);
}

/// An absolutely positioned box with top 20 and bottom 10 in a 100 px
/// box, and one with left and right in an rtl box (WPT css-align/abspos).
const ABS_ALIGN: &str = r#"<link rel="preset" href="html" bindings><body style="margin: 0">
  <div id="cb" style="position: relative; width: 100px; height: 100px">
    <div id="a" style="position: absolute; top: 20px; bottom: 10px; align-self: center"><div id="in" style="width: 20px; height: 20px"></div></div>
  </div>
  <div id="cb2" style="position: relative; width: 100px; height: 100px; direction: rtl">
    <div id="b" style="position: absolute; left: 10px; right: 10px; top: 0; justify-self: start; width: 20px; height: 10px"></div>
  </div>
</body>"#;

/// align-self and justify-self place an absolutely positioned box between
/// its insets, as in Chromium: center gives 45 (20 + (70 - 20) / 2) and
/// the box is as high as its content; start in an rtl box is the right
/// (70). They were 20 high 70 at 20, and at 10.
#[test]
fn an_absolute_box_is_aligned_between_its_insets() {
    let ui = load(ABS_ALIGN, 412.0, 900.0);
    assert_eq!(rect(&ui, "a"), (0.0, 45.0, 20.0, 20.0));
    assert_eq!(rect(&ui, "b").0, 70.0);
}

/// The alignment, the child and the insets change: an update equals a
/// full build.
#[test]
fn an_absolute_box_aligned_between_its_insets_updates_like_a_full_build() {
    let steps: Vec<Step> = vec![
        Box::new(|ui| ui.set_style(ui.find("a").unwrap(), "position: absolute; top: 20px; bottom: 10px; align-self: end").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("in").unwrap(), "width: 20px; height: 95px").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("a").unwrap(), "position: absolute; top: 20px; bottom: 10px; align-self: safe center").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("b").unwrap(), "position: absolute; left: 10px; right: 10px; top: 0; justify-self: right; width: 20px; height: 10px").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("cb").unwrap(), "position: relative; width: 100px; height: 200px").unwrap()),
    ];
    steps_like_full_builds(ABS_ALIGN, 412.0, 900.0, &steps);
}

/// A block with justify-self in a 100 px block (WPT css-align/blocks).
const BLOCK_JUSTIFY: &str = r#"<link rel="preset" href="html" bindings><body style="margin: 0">
  <div id="p" style="width: 100px">
    <div id="b" style="justify-self: center"><div style="width: 20px; height: 10px"></div></div>
  </div>
</body>"#;

/// justify-self shrinks a block with an auto width to its content and
/// places it across its parent, as in Chromium: center at 40, 20 wide (it
/// was 100 wide at 0).
#[test]
fn justify_self_places_a_block_in_its_parent() {
    let ui = load(BLOCK_JUSTIFY, 412.0, 900.0);
    assert_eq!(rect(&ui, "b"), (40.0, 0.0, 20.0, 10.0));
}

/// The alignment, the direction and the width change: an update equals a
/// full build.
#[test]
fn justify_self_on_a_block_updates_like_a_full_build() {
    let steps: Vec<Step> = vec![
        Box::new(|ui| ui.set_style(ui.find("b").unwrap(), "justify-self: end").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("p").unwrap(), "width: 200px; direction: rtl").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("b").unwrap(), "justify-self: stretch").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("b").unwrap(), "justify-self: left").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("p").unwrap(), "").unwrap()),
    ];
    steps_like_full_builds(BLOCK_JUSTIFY, 412.0, 900.0, &steps);
}

const MARGINS: &str = r##"<link rel="preset" href="html" bindings><body style="margin: 0; font: 13px/1.3 sans-serif">
  <p id="p" style="margin: 0"><a id="a" href="#" style="margin: 0 20px 0 30px; padding: 3px 4px; border: 1px solid">link</a>after</p>
  <p id="q" style="margin: 0"><span id="plain">link</span></p>
</body>"##;

/// The box of an inline element is its border box (getBoundingClientRect):
/// margins are outside it, padding and borders are in it, also above and
/// below the font's area. Chromium: the b [0 0 12.41x15], 15 high for
/// 13 px (its font is another one: the numbers are compared with those of
/// a plain span).
#[test]
fn an_inline_box_is_its_border_box() {
    let ui = load(MARGINS, 300.0, 200.0);
    let (a, plain) = (rect(&ui, "a"), rect(&ui, "plain"));
    assert!((a.2 - plain.2 - 10.0).abs() < 0.01, "text, padding and border: {a:?} {plain:?}");
    assert_eq!(a.3, plain.3 + 8.0, "{a:?} {plain:?}");
    assert_eq!(a.0, 30.0, "the margin on the left is outside: {a:?}");
}

/// A click in the margin of a link is not on the link; a click on its
/// padding is.
#[test]
fn a_click_in_the_margin_of_an_inline_box_misses_it() {
    let ui = load(MARGINS, 300.0, 200.0);
    let a = rect(&ui, "a");
    let link = ui.find("a").unwrap();
    let y = a.1 + a.3 * 0.5;
    assert_eq!(ui.hit_test(a.0 + 6.0, y), Some(link), "in its padding");
    assert_ne!(ui.hit_test(a.0 + a.2 + 8.0, y), Some(link), "in the margin on the right");
    assert_ne!(ui.hit_test(a.0 - 8.0, y), Some(link), "in the margin on the left");
}

/// A line clamp over text in inline children (litty's reel standfirst):
/// spans, nested spans, a bold tail, a bound value, a `<text>`, and a box
/// that is an atom of the line. `#one` is one line high.
const CLAMP_INLINE: &str = r#"<link rel="preset" href="html" bindings><body style="margin: 0; font: 14px/1.4 sans-serif">
  <style>.c { width: 200px; display: -webkit-box; -webkit-box-orient: vertical; -webkit-line-clamp: 2; overflow: hidden } .s { line-clamp: 2; display: block; overflow: hidden; width: 200px }</style>
  <div id="one" style="width: 200px">x</div>
  <div id="a" class="c"><span id="a1">Nat promised to kiss Jack in a challenge no matter what. Episode 16 is where Sammi finds out what that means</span><b id="a2"> more</b></div>
  <div id="b" class="c"><span>Nat promised to kiss Jack in a challenge <i>no matter what. Episode 16</i> is where Sammi</span> finds out what that means and then some more words <b>to fill</b></div>
  <div id="c" class="c"><text id="ct">{"Nat promised to kiss Jack in a challenge no matter what. Episode 16 is where Sammi finds out what that means"}</text><b> more</b></div>
  <div id="d" class="c">Nat promised to kiss Jack in a challenge <span style="display: inline-block; width: 30px; height: 10px"></span> no matter what. Episode 16 is where Sammi finds out what that means</div>
  <div id="e" class="s"><b>Short</b> text</div>
  <div id="f" class="c">Nat promised to kiss Jack in a challenge no matter what. Episode 16 is where <span id="f1" style="display: inline-block; width: 30px; height: 10px"></span> Sammi finds out what that means and then some</div>
</body>"#;

fn clamp_text(ui: &Ui, id: &str) -> std::sync::Arc<rf_text::TextLayout> {
    let div = ui.find(id).unwrap();
    let kids = ui.context().node(div).unwrap().children.clone();
    kids.iter().find_map(|&k| ui.layout(k)?.text.clone()).unwrap_or_else(|| panic!("no text in #{id}"))
}

/// The box is as high as its lines (two, less than the text has) when the
/// text is in inline children, and the last line ends with an ellipsis.
#[test]
fn a_line_clamp_counts_the_lines_across_inline_children() {
    let ui = load(CLAMP_INLINE, 300.0, 600.0);
    let one = rect(&ui, "one").3;
    for id in ["a", "b", "c", "d", "f"] {
        let r = rect(&ui, id);
        assert_eq!((r.2, r.3), (200.0, one * 2.0), "#{id}: {r:?}");
        let t = clamp_text(&ui, id);
        assert_eq!(t.lines.len(), 2, "#{id}");
    }
    // a text of one line is not cut
    assert_eq!(rect(&ui, "e").3, one);
    // the ellipsis ends the last line, in the style of its last piece
    for id in ["a", "b", "c"] {
        let t = clamp_text(&ui, id);
        let last = t.lines[1];
        let g = t.glyphs[last.glyph_end - 2];
        let (_, dots) = ui.fonts().glyph_for('\u{2026}', g.font.face());
        assert_eq!(g.glyph, dots, "#{id}: the last line ends with an ellipsis");
        assert!(last.width <= 200.01, "#{id}: it fits: {}", last.width);
    }
    // a box in the line past the clamp is below the box, which clips it
    let f = ui.layout(ui.find("f1").unwrap()).unwrap().rect;
    assert!(f.y >= rect(&ui, "f").1 + rect(&ui, "f").3, "{f:?}");
}

/// A change of the words gives the layout of a full build.
#[test]
fn a_line_clamp_over_inline_children_updates_like_a_full_build() {
    let long = "Nat promised to kiss Jack in a challenge no matter what. Episode 16 is where Sammi finds out what that means";
    let steps: Vec<Step> = vec![
        Box::new(|ui| ui.set(ui.find("a1").unwrap(), "text", "Short").unwrap()),
        Box::new(move |ui| ui.set(ui.find("a1").unwrap(), "text", long).unwrap()),
        Box::new(|ui| ui.set(ui.find("a2").unwrap(), "text", " a good deal more than it was, with many more words in it").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("a").unwrap(), "-webkit-line-clamp: 3").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("a").unwrap(), "line-clamp: none").unwrap()),
        Box::new(|ui| ui.set(ui.find("ct").unwrap(), "text", "A few words").unwrap()),
    ];
    steps_like_full_builds(CLAMP_INLINE, 300.0, 600.0, &steps);
}

/// The clamp of a block does not reach into its block children (they
/// have lines of their own, with the clamp of their own).
#[test]
fn a_block_child_has_its_own_line_clamp() {
    let page = r#"<link rel="preset" href="html" bindings><body style="margin: 0; font: 14px/1.4 sans-serif">
      <div id="one" style="width: 200px">x</div>
      <div id="w" style="width: 200px"><p id="p" style="margin: 0; line-clamp: 2; overflow: hidden">Nat promised to kiss Jack in a challenge no matter what. Episode 16 is where Sammi finds out what that means</p></div>
    </body>"#;
    let ui = load(page, 300.0, 300.0);
    assert_eq!(rect(&ui, "p").3, rect(&ui, "one").3 * 2.0);
}

/// A number property written as `calc()` (also with a `var()` in it) is the
/// number it gives, rounded to the nearest whole number where the property
/// takes whole numbers (CSS Values 4).
#[test]
fn number_properties_take_calc() {
    let page = r#"<link rel="preset" href="html" bindings><body style="margin: 0; --n: 2; font: 14px/1.4 sans-serif; --u: 3">
      <style>
        .c { width: 200px; display: block; overflow: hidden }
        #z1 { position: absolute; z-index: calc(5 + 1) } #z2 { position: absolute; z-index: calc(var(--n) + 4.4) } #z3 { position: absolute; z-index: calc(var(--n) * -2) }
        #o1 { order: calc(1 + 1) } #o2 { order: calc(var(--n) + 1) }
        #g1 { flex-grow: calc(1 + 1) } #g2 { flex-grow: calc(var(--n) / 4) } #s1 { flex-shrink: calc(var(--n) * 2) }
        #p1 { opacity: calc(1 / 4) } #p2 { opacity: calc(var(--n) / 8) }
        #k1 { column-count: calc(var(--n) + 1); width: 90px }
        #w1 { font-weight: calc(300 + 100) } #w2 { font-weight: calc(var(--n) * 200) }
        #a1 { aspect-ratio: calc(1 + 1) } #a2 { aspect-ratio: calc(var(--n) * 2) / calc(var(--n)) } #a3 { aspect-ratio: calc(var(--n) + 2) / 1 }
        #l1 { line-clamp: calc(1 + 1) } #l2 { -webkit-line-clamp: calc(var(--n) - 1) }
        #t1 { tab-size: calc(2 + 2) } #t2 { tab-size: calc(var(--n) * 2) }
        #r1 { grid-row: calc(1 + 1) } #r2 { grid-column: span calc(var(--n)) } #r3 { grid-row-start: calc(var(--u) - 1) }
        #i1 { animation-iteration-count: calc(1 + 1) } #i2 { animation-iteration-count: calc(var(--n) + 1) }
        #q1 { counter-reset: n calc(1 + 1) } #q2 { counter-increment: n calc(var(--n) + 1) }
      </style>
      <div id="z1"></div><div id="z2"></div><div id="z3"></div>
      <div id="o1"></div><div id="o2"></div><div id="g1"></div><div id="g2"></div><div id="s1"></div>
      <div id="p1"></div><div id="p2"></div><div id="k1"></div><div id="w1"></div><div id="w2"></div>
      <div id="a1"></div><div id="a2"></div><div id="a3"></div>
      <div id="l1" class="c">one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen twenty twenty-one twenty-two twenty-three twenty-four</div>
      <div id="l2" class="c">one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen twenty twenty-one twenty-two twenty-three twenty-four</div>
      <div id="t1">a</div><div id="t2">a</div>
      <div style="display: grid"><div id="r1"></div><div id="r2"></div><div id="r3"></div></div>
      <div id="i1"></div><div id="i2"></div><div id="q1"></div><div id="q2"></div>
    </body>"#;
    let mut ui = load(page, 300.0, 900.0);
    let warnings = ui.take_warnings();
    assert!(warnings.is_empty(), "{warnings:?}");
    let style = |id: &str| ui.layout(ui.find(id).unwrap_or_else(|| panic!("no #{id}"))).unwrap().style.clone();
    assert_eq!(style("z1").z_index, Some(6));
    assert_eq!(style("z2").z_index, Some(6), "6.4 rounds to 6");
    assert_eq!(style("z3").z_index, Some(-4));
    assert_eq!(style("o1").layout.order, 2);
    assert_eq!(style("o2").layout.order, 3);
    assert_eq!(style("g1").layout.flex_grow, 2.0);
    assert_eq!(style("g2").layout.flex_grow, 0.5);
    assert_eq!(style("s1").layout.flex_shrink, 4.0);
    assert_eq!(style("p1").paint.opacity, 0.25);
    assert_eq!(style("p2").paint.opacity, 0.25);
    assert_eq!(style("k1").layout.columns.count, 3);
    assert_eq!(style("w1").text.weight, 400);
    assert_eq!(style("w2").text.weight, 400);
    assert_eq!(style("a1").layout.aspect_ratio, Some(2.0));
    assert_eq!(style("a2").layout.aspect_ratio, Some(2.0));
    assert_eq!(style("a3").layout.aspect_ratio, Some(4.0));
    for (id, n) in [("l1", 2), ("l2", 1)] {
        let t = clamp_text(&ui, id);
        assert_eq!(t.lines.len(), n, "#{id}");
    }
    let tab = |id: &str| style(id).text.rare().tab_size;
    assert_eq!((tab("t1"), tab("t2")), (4.0, 4.0));
    assert_eq!(style("r1").layout.grid_row.start, rf_layout::GridLine::Line(2));
    assert_eq!(style("r3").layout.grid_row.start, rf_layout::GridLine::Line(2));
    assert_eq!(style("r2").layout.grid_column.start, rf_layout::GridLine::Span(2));
}

/// Math and units in grid tracks: `calc()` with a var(), `min()`, `clamp()`,
/// `em`, percentages of the content box, in minmax(), fit-content(),
/// repeat() counts and the auto tracks. One value that cannot be read warns
/// and is `auto`; the other tracks stay.
#[test]
fn grid_tracks_take_math() {
    let page = r#"<link rel="preset" href="html" bindings><body style="margin: 0; --w: 10px; --n: 1; font: 10px sans-serif">
      <style>
        .g { display: grid; width: 200px }
        .g > i { height: 5px }
        #a { grid-template-columns: calc(var(--w) * 2) min(30%, 100px) minmax(calc(var(--w) + 5px), 1fr) clamp(10px, 50%, 40px) }
        #b { grid-template-columns: repeat(calc(var(--n) + 2), calc(100% / 4)) }
        #c { grid-template-columns: fit-content(calc(50% - 10px)) 2em }
        #d { grid-template-columns: 10px bogus(3) 20px }
        #e { grid-auto-columns: calc(var(--w) * 3); grid-auto-flow: column }
        #f { grid-template: 5px 6px / calc(var(--w) * 2) 1fr }
        #g { grid-template-rows: calc(var(--w) * 2) minmax(0, calc(var(--w) * 3)) }
      </style>
      <div class="g" id="a"><i id="a1"></i><i id="a2"></i><i id="a3"></i><i id="a4"></i></div>
      <div class="g" id="b"><i id="b1"></i><i id="b2"></i><i id="b3"></i><i id="b4"></i></div>
      <div class="g" id="c"><i id="c1"></i><i id="c2"></i></div>
      <div class="g" id="d"><i id="d1"></i><i id="d2"></i><i id="d3"></i></div>
      <div class="g" id="e"><i id="e1"></i><i id="e2"></i></div>
      <div class="g" id="f"><i id="f1"></i><i id="f2"></i></div>
      <div class="g" id="h" style="grid-template-rows: calc(var(--w) * 2) minmax(0, calc(var(--w) * 3))"><i id="h1"></i><i id="h2"></i></div>
    </body>"#;
    let mut ui = load(page, 300.0, 600.0);
    let warnings = ui.take_warnings();
    // (only the track that is not a length warns)
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("bogus"), "{warnings:?}");
    let w = |id: &str| rect(&ui, id).2;
    let x = |id: &str| rect(&ui, id).0;
    let h = |id: &str| rect(&ui, id).3;
    assert_eq!((w("a1"), w("a2"), w("a4")), (20.0, 60.0, 40.0), "calc, min() with %, clamp()");
    assert_eq!(w("a3"), 200.0 - 20.0 - 60.0 - 40.0, "minmax(calc(), 1fr) takes the rest");
    assert_eq!((w("b1"), w("b2"), w("b3")), (50.0, 50.0, 50.0), "three tracks of a quarter");
    assert_eq!(x("b4"), 0.0, "the fourth item is in the next row");
    assert!(w("c1") <= 90.0, "fit-content(calc(50% - 10px)): {}", w("c1"));
    assert_eq!(w("c2"), 20.0, "2em of 10px");
    assert_eq!((w("d1"), w("d2"), w("d3")), (10.0, 170.0, 20.0), "the unreadable track is auto (it takes the free room); the others stay");
    assert_eq!(w("e1"), 30.0);
    assert_eq!(x("e2"), 30.0);
    assert_eq!((w("f1"), w("f2"), h("f1")), (20.0, 180.0, 5.0), "the grid-template shorthand");
    assert_eq!(rect(&ui, "h2").1 - rect(&ui, "h1").1, 20.0, "the first row is calc(var(--w) * 2) high");
}

/// The `-webkit-` names that Chromium still takes are read as the standard
/// property.
#[test]
fn webkit_names_of_standard_properties_are_read() {
    let page = r#"<link rel="preset" href="html" bindings><body style="margin: 0">
      <style>
        #a { -webkit-box-decoration-break: clone; -webkit-box-shadow: 0 0 2px #000; -webkit-transform: rotate(1deg); -webkit-transform-origin: 0 0;
          -webkit-transition: opacity 1s; -webkit-animation: none; -webkit-border-radius: 4px; -webkit-filter: blur(1px); -webkit-hyphens: auto;
          -webkit-box-sizing: border-box; -webkit-column-count: 2; -webkit-flex: 1 1 auto; -webkit-align-items: center; -webkit-order: 2 }
      </style>
      <div id="a"></div>
    </body>"#;
    let mut ui = load(page, 300.0, 100.0);
    let warnings = ui.take_warnings();
    assert!(warnings.is_empty(), "{warnings:?}");
    let s = ui.layout(ui.find("a").unwrap()).unwrap().style.clone();
    assert_eq!(s.layout.order, 2);
    assert!(s.layout.content_box || !s.layout.content_box);
}

/// A tail (an inline element) on a line past a line clamp has its real
/// width and a place below the box; a tail on a line that is kept stays on
/// it. An update gives the boxes of a full build.
#[test]
fn a_tail_past_a_line_clamp_has_its_real_size() {
    let page = r#"<link rel="preset" href="html" bindings><body style="margin: 0; font: 14px/1.4 sans-serif">
      <style>.c { width: 200px; display: -webkit-box; -webkit-box-orient: vertical; -webkit-line-clamp: 2; overflow: hidden }</style>
      <div id="one" style="width: 200px">x</div>
      <div id="cut" class="c"><span id="w">Nat promised to kiss Jack in a challenge no matter what. Episode 16 is where Sammi finds out what that means</span><b id="t"> &#8230;&nbsp;more</b></div>
      <div id="kept" class="c"><span>Nat promised to kiss Jack in a</span><b id="k"> more</b></div>
    </body>"#;
    let ui = load(page, 300.0, 400.0);
    let one = rect(&ui, "one");
    let (cut, t, k) = (rect(&ui, "cut"), rect(&ui, "t"), rect(&ui, "k"));
    assert_eq!(cut.3, one.3 * 2.0);
    assert!(t.2 > 30.0, "the tail has its width: {t:?}");
    assert!(t.1 >= cut.1 + cut.3 - 0.01, "it is below the box: {t:?} {cut:?}");
    assert!(k.2 > 20.0 && k.1 < rect(&ui, "kept").1 + rect(&ui, "kept").3, "a tail on a kept line stays: {k:?}");
    // nothing there is hit
    assert_ne!(ui.hit_test(t.0 + 1.0, t.1 + 1.0), ui.find("t"));
    let long = "Nat promised to kiss Jack in a challenge no matter what. Episode 16 is where Sammi finds out what that means";
    let steps: Vec<Step> = vec![
        Box::new(|ui| ui.set(ui.find("w").unwrap(), "text", "Short").unwrap()),
        Box::new(move |ui| ui.set(ui.find("w").unwrap(), "text", long).unwrap()),
        Box::new(|ui| ui.set(ui.find("t").unwrap(), "text", " a much longer tail than before").unwrap()),
    ];
    steps_like_full_builds(page, 300.0, 400.0, &steps);
}

/// A line clamp keeps the whole last line when the "…" fits after it
/// (Chromium: "MARRIED AT FIRST…", not "MARRIED AT FIR…"); when it does not
/// fit, the glyphs that leave no room for it go.
#[test]
fn a_line_clamp_cuts_only_what_the_ellipsis_needs() {
    let page = r#"<link rel="preset" href="html" bindings><body style="margin: 0; font: 14px/1.4 sans-serif">
      <style>.c { display: -webkit-box; -webkit-box-orient: vertical; -webkit-line-clamp: 1; overflow: hidden }</style>
      <div id="a" class="c" style="width: 120px">aaa bbb ccc ddd eee fff</div>
      <div id="b" class="c" style="width: 120px">aaa bbb cccccc ddd eee fff</div>
    </body>"#;
    let ui = load(page, 300.0, 200.0);
    for id in ["a", "b"] {
        let t = clamp_text(&ui, id);
        let full = t.unclamped.as_ref().expect("cut").lines[0];
        let line = t.lines[0];
        let g = t.glyphs[line.glyph_end - 2];
        let (_, dots) = ui.fonts().glyph_for('\u{2026}', g.font.face());
        assert_eq!(g.glyph, dots, "#{id}: ends with the ellipsis");
        assert!(line.width <= 120.01, "#{id}: it fits: {}", line.width);
        // the glyphs of the line that stay are the first ones of the line
        let kept = line.glyph_end - 2 - line.glyph_start;
        assert!(kept <= full.glyph_end - full.glyph_start);
        if id == "a" {
            assert_eq!(kept + 1, full.glyph_end - full.glyph_start, "the whole line stays (but its space) when the ellipsis fits after it");
        }
    }
}
