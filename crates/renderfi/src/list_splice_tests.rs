//! A list that changes in place against the same list built at once.
//!
//! One UI gets random changes of a feed of cards (tests/common/feed_cards.rs):
//! rows put in anywhere, taken out, moved, a field of a row changed, one
//! change per frame, as an app sends them. The other UI is made new from
//! the rows the first one ends with. Their trees, boxes, texts and
//! display lists (what is drawn, so the pixels) must be the same, at the
//! top of the page and scrolled down. In the three forms of the feed: a
//! plain repeat, cards with `content-visibility: auto` (with a set size,
//! so that what showed before does not count) and a virtual repeat.
//!
//! `RF_SEED` and `RF_CASES` run other and more cases.

use crate::incremental_tests::{env_number, glyphs_placed, nearly};
use crate::*;
use rf_util::Rng;

#[path = "../tests/common/feed_cards.rs"]
mod feed_cards;
use feed_cards::{Form, feed_of, feed_with, frame, splice};
use std::collections::HashMap;

/// What the UI shows, node by node in tree order: the type, the box, the
/// content box and the width of the text. Node ids are not in it (the
/// two UIs made their nodes in another order).
/// `from`: the node to start at (else the root); boxes count from `origin`.
fn boxes(ui: &Ui, from: Option<NodeId>, origin: (f32, f32)) -> Vec<String> {
    let ctx = ui.context();
    let mut out = Vec::new();
    let mut stack: Vec<NodeId> = from.or(ctx.root()).into_iter().collect();
    let at = |r: Rect| (r.x - origin.0, r.y - origin.1, r.width, r.height);
    while let Some(n) = stack.pop() {
        let Some(node) = ctx.node(n) else { continue };
        let ty = ctx.registry().get(node.ty).map(|t| ctx.atom_name(t.name).unwrap_or_default()).unwrap_or_default();
        let what = match ui.layout(n) {
            Some(l) => format!("{ty} {:?} {:?} {:?}", at(l.rect), at(l.content), l.text.as_ref().map(|t| (t.width, t.height))),
            None => format!("{ty} (no box)"),
        };
        out.push(what);
        stack.extend(node.children.iter().rev().copied());
    }
    out
}

/// What is drawn, as text (glyphs at their places, no cache numbers).
fn picture(ui: &mut Ui) -> Vec<String> {
    let mut list = ui.display_list().flatten();
    for c in &mut list.cmds {
        if let rf_render::Cmd::PushLayer(layer) = c {
            layer.cache = None;
        }
    }
    glyphs_placed(&mut list);
    list.cmds.iter().map(|c| format!("{c:?}")).collect()
}

/// The cards that have nodes, by their ids, in tree order.
fn cards(ui: &Ui) -> Vec<(String, NodeId)> {
    ui.select(".card").unwrap().into_iter().map(|c| (ui.get(c, "data-id").map(|v| format!("{v:?}")).unwrap_or_default(), c)).collect()
}

/// A virtual list: the same cards are built, and each is the same inside
/// (from its own corner). Where they are differs: the sizes the list
/// measured before stand in for its estimates, so down the page the
/// window of built cards can be another: then a card is compared only
/// when the cards built next to it are the same (rules with `+` and
/// `:first-child` see the built cards).
fn differ_cards(a: &Ui, b: &Ui, top: bool) -> Option<String> {
    let (ca, cb) = (cards(a), cards(b));
    let ids = |c: &[(String, NodeId)]| c.iter().map(|c| c.0.clone()).collect::<Vec<_>>().join(" ");
    if top && ids(&ca) != ids(&cb) {
        return Some(format!("the cards built: {} | {}", ids(&ca), ids(&cb)));
    }
    let around = |c: &[(String, NodeId)], k: usize| (k.checked_sub(1).map(|p| c[p].0.clone()), c.get(k + 1).map(|n| n.0.clone()));
    for (ka, (id, x)) in ca.iter().enumerate() {
        let Some(kb) = cb.iter().position(|c| &c.0 == id) else { continue };
        let y = &cb[kb].1;
        if around(&ca, ka) != around(&cb, kb) {
            continue;
        }
        let corner = |ui: &Ui, n: NodeId| ui.layout(n).map_or((0.0, 0.0), |l| (l.rect.x, l.rect.y));
        let (ba, bb) = (boxes(a, Some(*x), corner(a, *x)), boxes(b, Some(*y), corner(b, *y)));
        if let Some(k) = (0..ba.len().max(bb.len())).find(|&k| ba.get(k).zip(bb.get(k)).is_none_or(|(p, q)| !nearly(p, q))) {
            let all: Vec<String> = (0..ba.len().max(bb.len())).filter(|&k| ba.get(k).zip(bb.get(k)).is_none_or(|(p, q)| !nearly(p, q))).take(14).map(|k| format!("\n  {k}: {:?} | {:?}", ba.get(k), bb.get(k))).collect();
            return Some(format!("card {id}, node {k}: after the changes {:?}, built at once {:?}{}", ba.get(k), bb.get(k), all.concat()));
        }
    }
    None
}

/// The two UIs show the same, or a message that says where they differ.
fn differ(a: &mut Ui, b: &mut Ui) -> Option<String> {
    let (ba, bb) = (boxes(a, None, (0.0, 0.0)), boxes(b, None, (0.0, 0.0)));
    if ba.len() != bb.len() {
        let ids = |ui: &Ui| cards(ui).into_iter().map(|(id, c)| format!("{id}{}", if ui.layout(c).is_some() { "" } else { "(no box)" })).collect::<Vec<_>>().join(" ");
        return Some(format!("{} nodes after the changes, {} when built at once; the cards: {} | {}", ba.len(), bb.len(), ids(a), ids(b)));
    }
    if let Some(k) = (0..ba.len()).find(|&k| !nearly(&ba[k], &bb[k])) {
        return Some(format!("node {k} of {}: after the changes {}, built at once {}", ba.len(), ba[k], bb[k]));
    }
    let (pa, pb) = (picture(a), picture(b));
    if let Some(k) = (0..pa.len().max(pb.len())).find(|&k| pa.get(k).zip(pb.get(k)).is_none_or(|(x, y)| !nearly(x, y))) {
        return Some(format!("command {k} of {} and {}: after the changes {:?}, built at once {:?}", pa.len(), pb.len(), pa.get(k), pb.get(k)));
    }
    None
}

/// The page scrolls to `y` in both, and both are compared there.
fn scrolled(form: Form, a: &mut Ui, b: &mut Ui, y: f32, what: &str) {
    for ui in [&mut *a, &mut *b] {
        let root = ui.context().root().unwrap();
        ui.set_scroll_offset(root, 0.0, y);
        // (shown and skipped cards, virtual rows that come: settled)
        for _ in 0..3 {
            frame(ui);
        }
    }
    let d = match form {
        Form::Virtual => differ_cards(a, b, y == 0.0),
        _ => differ(a, b),
    };
    if let Some(d) = d {
        panic!("{what}, scrolled to {y}: {d}");
    }
}

/// One random change of the list `ids`, done to `ui`. `next`: the next
/// new card. Returns what it did, for the message of a failure.
fn change(r: &mut Rng, ui: &mut Ui, ids: &mut Vec<usize>, next: &mut usize, likes: &mut HashMap<usize, bool>) -> String {
    match r.below(10) {
        // a page or a few cards put in: at the end (most), at the top, anywhere
        0..=4 => {
            let most = if r.one_in(3) { 20 } else { 4 };
            let n = 1 + r.below(most);
            let at = match r.below(3) {
                0 => ids.len(),
                1 => 0,
                _ => r.below(ids.len() + 1),
            };
            let new: Vec<usize> = (*next..*next + n).collect();
            *next += n;
            splice(ui, at, 0, &new);
            ids.splice(at..at, new);
            format!("{n} put in at {at}")
        }
        // a few taken out
        5 | 6 if !ids.is_empty() => {
            let at = r.below(ids.len());
            let n = (1 + r.below(4)).min(ids.len() - at);
            ui.splice_list("feed.rows", at, n, Vec::new());
            ids.drain(at..at + n);
            format!("{n} taken out at {at}")
        }
        // taken out and put in at once (a card replaced)
        7 if !ids.is_empty() => {
            let at = r.below(ids.len());
            splice(ui, at, 1, &[*next]);
            ids[at] = *next;
            *next += 1;
            format!("one replaced at {at}")
        }
        // a card moves
        8 if ids.len() > 1 => {
            let from = r.below(ids.len());
            let k = ids.remove(from);
            let to = r.below(ids.len() + 1);
            ids.insert(to, k);
            ui.move_list_row("feed.rows", from, to);
            format!("moved from {from} to {to}")
        }
        // a field changes: the like of a card (its class and its count)
        _ if !ids.is_empty() => {
            let i = ids[r.below(ids.len())];
            let on = !liked(i, likes);
            likes.insert(i, on);
            ui.patch_row("feed.rows", &format!("c{i}"), vec![("liked".into(), Value::Bool(on)), ("likes".into(), Value::Int(i as i64 + on as i64))]);
            format!("card {i} liked: {on}")
        }
        _ => "nothing".into(),
    }
}

/// Is card `i` liked: as it was made, or as a change set it.
fn liked(i: usize, likes: &HashMap<usize, bool>) -> bool {
    likes.get(&i).copied().unwrap_or(i.is_multiple_of(3))
}

/// The rows of the cards `ids` with the likes that changes set.
fn rows_of(ids: &[usize], likes: &HashMap<usize, bool>) -> Vec<Row> {
    ids.iter()
        .map(|&i| match likes.get(&i) {
            Some(&on) => feed_cards::row(i).with("liked", Value::Bool(on)).with("likes", Value::Int(i as i64 + on as i64)),
            None => feed_cards::row(i),
        })
        .collect()
}

fn run(form: Form, seed: u64, cases: u64) {
    let mut r = Rng::new(seed);
    for case in 0..cases {
        let mut ids: Vec<usize> = (0..r.below(12)).collect();
        let mut next = 1000;
        let mut likes = HashMap::new();
        let mut a = feed_of(form, "700px", &ids);
        let mut steps = Vec::new();
        for _ in 0..4 + r.below(8) {
            steps.push(change(&mut r, &mut a, &mut ids, &mut next, &mut likes));
            frame(&mut a);
        }
        frame(&mut a);
        let mut b = feed_with(form, "700px", &ids, rows_of(&ids, &likes));
        let what = format!("{}: case {case} (seed {seed:#x}): {}", form.name(), steps.join(", "));
        // (at the top: a virtual list keeps the row in view in place when
        // rows come above it, so its offset can differ from a list built at once)
        scrolled(form, &mut a, &mut b, 0.0, &what);
        // down the page: cards that were out of view show, virtual rows come
        if ids.len() > 3 {
            scrolled(form, &mut a, &mut b, 1500.0, &what);
            scrolled(form, &mut a, &mut b, 700.0 * ids.len() as f32 / 2.0, &what);
        }
    }
}

#[test]
fn a_spliced_plain_list_is_the_list_built_at_once() {
    run(Form::Plain, env_number("RF_SEED", 0x5911_CE00_0000_0001), env_number("RF_CASES", 12));
}

#[test]
fn a_spliced_list_of_skipped_cards_is_the_list_built_at_once() {
    run(Form::Skip, env_number("RF_SEED", 0x5911_CE00_0000_0002), env_number("RF_CASES", 12));
}

/// (It found a bug: a virtual row is a box with `position: absolute`, and
/// the room below such a box squeezed its auto height, so a flex column in
/// it shrank a grid with `overflow: hidden` to nothing.)
#[test]
fn a_spliced_virtual_list_is_the_list_built_at_once() {
    run(Form::Virtual, env_number("RF_SEED", 0x5911_CE00_0000_0003), env_number("RF_CASES", 12));
}

/// A page of 20 cards that lands under the view: with
/// `content-visibility: auto` nothing inside the new cards is styled or
/// laid out; when the page scrolls to them, they are as cards built in
/// view.
#[test]
fn a_virtual_feed_anchors_only_away_from_the_top() {
    let ids: Vec<usize> = (0..30).collect();
    let mut ui = feed_of(Form::Virtual, "700px", &ids);
    let root = ui.context().root().unwrap();
    splice(&mut ui, 0, 0, &[1000, 1001, 1002]);
    for _ in 0..3 {
        frame(&mut ui);
    }
    assert_eq!(ui.scroll_offset(root).1, 0.0, "at the top the page does not move");
    assert_eq!(cards(&ui)[0].0, "String(\"c1000\")", "the new cards show at the top");
    // down the page: the card in view stays where it is on the screen
    ui.set_scroll_offset(root, 0.0, 3000.0);
    for _ in 0..3 {
        frame(&mut ui);
    }
    // (a card in view)
    let card = cards(&ui).into_iter().map(|c| c.1).find(|&c| ui.screen_rect(c).is_some_and(|r| r.y + r.height > 100.0)).expect("a card in view");
    let seen = ui.screen_rect(card).map(|r| r.y);
    splice(&mut ui, 0, 0, &[1003, 1004]);
    for _ in 0..3 {
        frame(&mut ui);
    }
    let now = ui.screen_rect(card).map(|r| r.y);
    assert!(ui.scroll_offset(root).1 > 3000.0, "the page moves with the cards put in above");
    assert!(seen.zip(now).is_some_and(|(a, b)| (a - b).abs() < 1.0), "the card in view stays in place: {seen:?} {now:?}");
}

#[test]
/// A box with `position: absolute`, `top` and an auto height is as high as
/// its content, whatever room is below it (CSS 2 10.6.4): a flex column in
/// it does not shrink its items. Chromium: the grid is 444.6 px high.
fn an_absolute_box_with_an_auto_height_is_as_high_as_its_content() {
    for (name, card) in [("static", ""), ("abs", "position:absolute;left:0;right:0;top:0"), ("abs-col", "position:absolute;left:0;right:0;top:0;display:flex;flex-direction:column"), ("abs-col-pad", "position:absolute;left:0;right:0;top:0;display:flex;flex-direction:column;padding:12px;margin:0 8px")] {
        let mut ui = Ui::with_threads(1);
        let root = ui.load_markup(&format!(r#"<!DOCTYPE html><link rel="preset" href="html"><html><body style="margin:0"><div style="position:relative;width:393px;height:100px"><article style="{card}"><div id="g" style="display:grid;grid-template-columns:1fr 1fr;gap:4px;overflow:hidden"><figure style="margin:0;position:relative;aspect-ratio:4/3;grid-column:span 2"><figcaption style="position:absolute;left:6px;bottom:6px">Pic</figcaption></figure><figure style="margin:0;position:relative;aspect-ratio:4/3"></figure></div></article></div></body></html>"#)).unwrap();
        ui.set_root(root).unwrap();
        ui.update(393.0, 852.0);
        let g = ui.find("g").unwrap();
        let want = if name == "abs-col-pad" { 399.625 } else { 444.625 };
        assert_eq!(ui.layout(g).map(|l| l.rect.height), Some(want), "{name}");
    }
}

#[test]
fn cards_that_land_out_of_view_wait_for_their_styles() {
    let ids: Vec<usize> = (0..20).collect();
    let mut a = feed_of(Form::Skip, "auto 700px", &ids);
    let before = a.stats().nodes;
    let new: Vec<usize> = (20..40).collect();
    splice(&mut a, 20, 0, &new);
    frame(&mut a);
    let w = a.frame_work();
    // the 20 cards themselves, and the cards above them whose place changed (`:last-child`)
    assert!(w.sum.styled <= 30, "{} nodes styled for a page out of view", w.sum.styled);
    assert!(w.sum.laid_out <= 30, "{} nodes laid out for a page out of view", w.sum.laid_out);
    assert!(a.stats().nodes <= before + 25, "{} styled nodes, {before} before", a.stats().nodes);
    // what caused it: the list and its markup
    let causes = a.frame_causes();
    assert!(causes.iter().any(|c| c.kind == CauseKind::ListChange && c.path == "feed.rows" && c.added == 20 && c.nodes_made > 20 * 150), "{causes:?}");
    assert!(a.frame_report().contains("list feed.rows: 20 rows put in at 20"), "{}", a.frame_report());
    // scrolled there: the same as a feed built with the cards in view
    let mut b = feed_of(Form::Skip, "auto 700px", &(0..40).collect::<Vec<_>>());
    for ui in [&mut a, &mut b] {
        let root = ui.context().root().unwrap();
        let card = ui.select(".card[data-id=c30]").unwrap()[0];
        let y = ui.layout(card).unwrap().rect.y;
        ui.set_scroll_offset(root, 0.0, y);
        for _ in 0..3 {
            frame(ui);
        }
        let inner = ui.select(".card[data-id=c30] .title").unwrap()[0];
        assert!(ui.layout(inner).is_some_and(|l| l.rect.height > 10.0), "card 30 is laid out in view");
    }
    let (ta, tb) = (a.select(".card[data-id=c30] .title").unwrap()[0], b.select(".card[data-id=c30] .title").unwrap()[0]);
    assert_eq!(a.computed(ta, "font-size"), b.computed(tb, "font-size"));
    let (la, lb) = (a.layout(ta).unwrap(), b.layout(tb).unwrap());
    assert!((la.rect.height - lb.rect.height).abs() < 0.01 && (la.rect.width - lb.rect.width).abs() < 0.01, "{:?} {:?}", la.rect, lb.rect);
}
