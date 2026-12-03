//! What a page of new rows costs when it lands at the end of a feed
//! (tests/common/feed_page.rs): the work of the style pass, as counts.
//! The counts are those of the new nodes. They do not grow with the
//! length of the list, and each has a limit per new node, so that a
//! change that makes the landing cost more fails here. The allocations
//! are counted in tests/feed_landing.rs; the times are in
//! docs/perf-log.md, section 19.

use crate::frame::Totals;
use crate::*;

#[path = "../tests/common/feed_page.rs"]
mod feed_page;

/// The rows that land.
const NEW: usize = 5;
/// Rules asked per new node (`Totals::rule_tests`). The sheets of the
/// page have 600 rules for other screens and 120 `:has()` rules, and
/// `:has()` rules that are filed under no class (`:root:has(.feed)`,
/// `.page:has(.feed) > :not([data-section])`): those are asked only of
/// the nodes that the part without the `:has()` fits.
const RULE_TESTS: u64 = 5;

/// What the frame of a landing did: the counts, and the nodes that came.
fn landing(len: usize) -> (Totals, u64) {
    landing_of(len, NEW)
}

/// `landing` for `n` new rows.
fn landing_of(len: usize, n: usize) -> (Totals, u64) {
    landing_after(feed_page::feed(len), len, n)
}

/// `n` rows land in `ui`, which has `len` rows.
fn landing_after(mut ui: Ui, len: usize, n: usize) -> (Totals, u64) {
    let (before, nodes) = (ui.frame.totals, ui.stats().nodes);
    feed_page::land(&mut ui, len, n);
    let t = ui.frame.totals;
    let work = Totals {
        updates: t.updates - before.updates,
        styled: t.styled - before.styled,
        matched: t.matched - before.matched,
        memo_hits: t.memo_hits - before.memo_hits,
        rule_tests: t.rule_tests - before.rule_tests,
        sheets: t.sheets - before.sheets,
        computed: t.computed - before.computed,
        named: t.named - before.named,
        lifted: t.lifted - before.lifted,
    };
    (work, (ui.stats().nodes - nodes) as u64)
}

#[test]
fn new_rows_cost_the_same_at_the_end_of_a_long_list() {
    let (short, nodes) = landing(12);
    let (long, long_nodes) = landing(96);
    println!("{NEW} rows, {nodes} nodes, after 12 rows: {short:?}");
    println!("{NEW} rows, {long_nodes} nodes, after 96 rows: {long:?}");
    assert_eq!(nodes, long_nodes, "the same rows land");
    // (the `::before` and `::after` nodes of the new rows are made before the styles)
    // (nor does the first word of the observer of a row that is not in
    // view style the row again in the frame's second update)
    assert_eq!(short.updates, 1, "one round of style and layout");
    // the new nodes are styled, and the row that was the last one. (A
    // `span` that holds a block is styled a second time, from the rules
    // it matched, and then the block and what is in it: four nodes. Not
    // the span with all in it, and then the block with all in it again.)
    assert!(short.styled <= nodes + 5 * NEW as u64, "{} nodes styled for {nodes} new nodes", short.styled);
    // (and the block in a `span`, with what is in it, a second time)
    assert!(short.matched <= nodes + 4 * NEW as u64, "{} nodes matched for {nodes} new nodes", short.matched);
    // (the rows differ in `data-reel` and `aria-label`, which rules ask
    // for: the match memo takes them as alike. The last row is not as
    // the others: the rules ask for `:last-child`.)
    assert!(short.memo_hits * 10 >= short.matched * 7, "the match memo knew {} of {} new nodes", short.memo_hits, short.matched);
    // (each card sets `--tone`: what is in a card and reads no variable
    // takes the sheet of the card before; a button with `font: inherit`
    // takes the sheet of a button that read the same font above)
    assert!(short.sheets <= 3 * NEW as u64, "{} sheets made for {NEW} new rows", short.sheets);
    // (a `<show>` has `display` set on it, a picture a `style`, a text
    // stands under one of a few fonts: each takes the style of the alike
    // node of the row before)
    assert!(short.computed <= 5 * NEW as u64, "{} styles computed for {NEW} new rows", short.computed);
    assert!(short.rule_tests <= RULE_TESTS * nodes, "{} rules asked for {nodes} new nodes: over {RULE_TESTS} per node", short.rule_tests);
    // (the names in use follow the tree: the new nodes, and the nodes around them that changed)
    assert!(short.named <= nodes + 3 * NEW as u64, "the names of {} nodes were read for {nodes} new nodes", short.named);
    assert_eq!(short, long, "the work does not grow with the list");
}

/// The text of the `::before` (0) or `::after` (1) node of the node `sel`.
fn generated_text(ui: &Ui, sel: &str, k: usize) -> Option<String> {
    let host = ui.select(sel).unwrap()[0];
    let node = ui.context().node(host).unwrap();
    let g = if k == 0 { node.children.first() } else { node.children.last() }.copied()?;
    let tag = if k == 0 { rf_markup::Generated::Before.tag() } else { rf_markup::Generated::After.tag() };
    let n = ui.context().node(g)?;
    (ui.context().atom_name(ui.context().registry().get(n.ty)?.name).as_deref() == Some(tag)).then(|| n.get_set(atoms::TEXT).and_then(Value::as_str).unwrap_or("").to_string())
}

/// The `::before` and `::after` nodes of rows that land are made before
/// the rows are styled, in the same update. They are what the rules say
/// (`extra`: more rules), also for a `content` that needs the styles or
/// the counters: then the look after the update makes them, in a second
/// round. Returns the rounds of the landing.
fn land_with_generated(extra: &str) -> u64 {
    let css = format!(
        "<style>
        .list {{ --label: 'v' }}
        .r::before {{ content: 'a' }}
        .r.on::after {{ content: attr(data-x) }}
        .r + .r::before {{ content: '+' }}
        .r:empty::after {{ content: 'e' }}
        {extra}</style>"
    );
    let page = format!("<link rel=\"preset\" href=\"html\">{css}<div class=\"list\" style=\"width: 300px\"><repeat each={{rows}}><div id={{item.id}} class={{[\"r\", item.on && \"on\", item.c && \"c\", item.v && \"v\", item.q && \"q\"]}} data-x={{item.x}}><show when={{item.full}}><span>{{item.x}}</span></show></div></repeat></div>");
    let row = |i: usize| Row::new(format!("k{i}")).with("id", format!("r{i}")).with("on", i.is_multiple_of(2)).with("c", i.is_multiple_of(3)).with("v", i % 3 == 1).with("q", i % 3 == 2).with("full", i % 4 != 3).with("x", format!("x{i}"));
    let mut ui = Ui::with_threads(1);
    ui.set_list("rows", (0..2).map(row).collect());
    let root = ui.load_markup(&page).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    for _ in 0..3 {
        ui.needs_render(400.0, 300.0);
    }
    let before = ui.frame.totals.updates;
    ui.splice_list("rows", 2, 0, (2..8).map(row).collect());
    ui.needs_render(400.0, 300.0);
    let rounds = ui.frame.totals.updates - before;
    for i in 0..8usize {
        let sel = format!("#r{i}");
        let mut want_before = if i == 0 { "a" } else { "+" }.to_string();
        if extra.contains(".c::before") && i.is_multiple_of(3) {
            want_before = format!("{}", i / 3 + 1);
        }
        if extra.contains(".v::before") && i % 3 == 1 {
            want_before = "v".into();
        }
        if extra.contains(".q::before") && i % 3 == 2 {
            want_before = "q".into();
        }
        assert_eq!(generated_text(&ui, &sel, 0), Some(want_before), "the ::before of row {i} with {extra:?}");
        let want_after = if i % 4 == 3 { Some("e".to_string()) } else if i.is_multiple_of(2) { Some(format!("x{i}")) } else { None };
        assert_eq!(generated_text(&ui, &sel, 1), want_after, "the ::after of row {i} with {extra:?}");
    }
    rounds
}

/// One row that lands costs about a fifth of five rows, and a small
/// part that every landing has: no step asks every rule of the sheets
/// (600 for other screens, 150 with `:has()`) for each kind of new node.
#[test]
fn one_new_row_costs_its_share_of_five() {
    // A page that had a landing before: every kind of row was seen once
    // as the page is now. (The HTML preset gives `html` its `light`
    // class after the first frame: what the match memo kept for the
    // rows of the first frame is for another root.)
    let warm = || {
        let mut ui = feed_page::feed(12);
        feed_page::land(&mut ui, 12, 12);
        ui
    };
    let (one, one_nodes) = landing_after(warm(), 24, 1);
    let (five, five_nodes) = landing_after(warm(), 24, 5);
    println!("1 row, {one_nodes} nodes: {one:?}");
    println!("5 rows, {five_nodes} nodes: {five:?}");
    assert_eq!(one.updates, 1);
    // the part of every landing, in rules asked: what one row costs more than its share
    let fixed = one.rule_tests as i64 - (five.rule_tests as i64 - one.rule_tests as i64) / 4;
    println!("rules asked for a landing, apart from its rows: about {fixed}");
    assert!(fixed <= 10 * one_nodes as i64, "{fixed} rules asked for a landing, apart from its rows ({one_nodes} nodes a row)");
    assert!(one.memo_hits * 10 >= one.matched * 8, "the match memo knew {} of the {} nodes of one new row", one.memo_hits, one.matched);
    assert!(one.styled <= one_nodes + 12 && one.sheets <= 4 && one.computed <= 6, "one row: {one:?}");
}

/// The rows are watched (`on-intersect`). New rows get their first entry;
/// the rows that were there, far above the view, are not looked at.
#[test]
fn watched_rows_that_land_cost_the_new_ones() {
    let looked = |len: usize| {
        let mut ui = feed_page::feed(len);
        let before = ui.observer_stats();
        feed_page::land(&mut ui, len, NEW);
        let now = ui.observer_stats();
        assert_eq!(now.observed - before.observed, NEW);
        assert_eq!(now.entries - before.entries, NEW as u64, "each new row is told once");
        now.checked - before.checked
    };
    let (short, long) = (looked(12), looked(96));
    assert!(short <= 2 * NEW as u64, "{short} nodes measured for {NEW} new rows");
    assert_eq!(short, long, "the rows that were there are not measured again");
}

/// New rows bring new names (the atoms of ids and attributes). The
/// tables of names for selectors get the new ones added: a `select`
/// after the landing finds a node by a name that is new, and one before
/// it by an old one.
#[test]
fn select_knows_the_names_that_came_with_new_rows() {
    let mut ui = feed_page::feed(12);
    assert_eq!(ui.select(".reel").unwrap().len(), 12);
    let tables = ui.frame.names(&ui.ctx);
    let atoms = tables.atoms.len();
    drop(tables);
    feed_page::land(&mut ui, 12, NEW);
    let stage = ui.select(".reel-stage").unwrap()[14];
    ui.set(stage, "data-fresh-name", "yes").unwrap();
    ui.set(stage, "class", "reel-stage a-class-never-seen").unwrap();
    assert_eq!(ui.select("[data-fresh-name=yes]").unwrap(), [stage]);
    assert_eq!(ui.select(".a-class-never-seen").unwrap(), [stage]);
    assert_eq!(ui.select(".reel").unwrap().len(), 12 + NEW);
    let tables = ui.frame.names(&ui.ctx);
    assert!(tables.atoms.len() > atoms && tables.atoms.len() == ui.ctx.atom_count());
    assert_eq!(tables.atoms, ui.ctx.atom_names(), "the list that grew is the list made anew");
}

/// `Ui::frame_work` has all updates of a frame; `Ui::stats` only the last.
#[test]
fn the_work_of_a_frame_is_the_sum_of_its_updates() {
    let mut ui = feed_page::feed(12);
    // (a frame at rest: no update did work)
    feed_page::frame(&mut ui);
    assert_eq!(ui.frame_work().updates, 0);
    let (before, nodes) = (ui.frame.totals, ui.stats().nodes);
    ui.splice_list("feed.rows", 12, 0, feed_page::rows(12, NEW));
    ui.needs_render(feed_page::W, feed_page::H);
    // the app writes after the first update: a second update in the frame
    let cover = ui.select(".cover").unwrap()[0];
    ui.set_class(cover, "cover--text", true).unwrap();
    let _ = ui.prepare_frame(feed_page::W, feed_page::H);
    let (work, last, t) = (ui.frame_work(), ui.stats(), ui.frame.totals);
    assert_eq!(work.updates as u64, t.updates - before.updates);
    assert_eq!(work.updates, 2);
    assert_eq!(work.sum.styled as u64, t.styled - before.styled, "the nodes styled in both updates");
    assert_eq!(work.sum.matched as u64, t.matched - before.matched);
    assert!(last.styled < 10 && work.largest.styled as u64 >= (ui.stats().nodes - nodes) as u64, "the last update is the small one: {} styled, the largest {}", last.styled, work.largest.styled);
    assert_eq!(work.sum.styled, work.largest.styled + last.styled);
    assert!(work.sum.layout_micros >= work.largest.layout_micros && work.sum.relayout);
    assert_eq!((work.sum.nodes, work.sum.commands, work.sum.painted), (last.nodes, last.commands, last.painted), "the display list is the frame's");
    // the next frames start anew (the first may style a row that came into view)
    feed_page::frame(&mut ui);
    assert!(ui.frame_work().updates <= 1 && ui.frame_work().sum.styled < 10);
    feed_page::frame(&mut ui);
    assert_eq!(ui.frame_work().updates, 0);
}

#[test]
fn the_generated_nodes_of_new_rows_are_made_with_them() {
    assert_eq!(land_with_generated(""), 1, "text and attr(): one round");
    // (what the first round cannot know: the next ones make it)
    assert!(land_with_generated(".list { counter-reset: n } .c { counter-increment: n } .c::before { content: counter(n) !important }") > 1, "a counter");
    assert_eq!(land_with_generated(".v::before { content: var(--label) !important }"), 2, "a variable");
    // (the size of a container that was there before is known: one round,
    // and the look after it asks every rule again)
    assert_eq!(land_with_generated(".list { container-type: inline-size } @container (min-width: 100px) { .q::before { content: 'q' !important } }"), 1, "a rule in an @container");
}

/// A feed of `len` cards in a scroll container, each with two positioned
/// badges: one with a `z-index`, one drawn after the text that follows
/// it. Both are lifted, and drawn from the root.
fn badge_page(len: usize) -> Ui {
    let page = r#"<link rel="preset" href="html"><style>
        html, body { margin: 0 }
        .feed { height: 600px; overflow: auto }
        .card { position: relative; height: 80px; margin: 4px; background: #eee }
        .badge { position: absolute; top: 4px; right: 4px; width: 20px; height: 20px; z-index: 1; background: #c33 }
        .tag { position: absolute; left: 4px; top: 4px; width: 10px; height: 10px; background: #33c }
        </style><div class="feed"><repeat each={cards}><div class="card"><span class="tag"></span><p>{item.title}</p><span class="badge"></span></div></repeat></div>"#;
    let mut ui = Ui::with_threads(1);
    // (chunks of the size of a release build)
    ui.frame.chunk_size = 32;
    ui.set_list("cards", (0..len).map(badge_card).collect());
    let root = ui.load_markup(page).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    for _ in 0..3 {
        feed_page::frame(&mut ui);
        ui.display_list();
    }
    ui
}

fn badge_card(i: usize) -> Row {
    Row::new(format!("c{i}")).with("title", format!("Card {i}"))
}

/// The lists of lifted nodes follow a landing (lift.rs): the work is the
/// new card's badges, the same for a feed of 10 cards and one of 500.
/// The display list tests the badges a chunk at a time: a chunk far from
/// the view is one test.
#[test]
fn a_landing_costs_its_own_badges() {
    let run = |len: usize| -> (u64, u64, u64) {
        let mut ui = badge_page(len);
        // (the first landing makes what each landing then has)
        ui.splice_list("cards", len, 0, vec![badge_card(len)]);
        feed_page::frame(&mut ui);
        ui.display_list();
        let (lifted, tests) = (ui.frame.totals.lifted, ui.frame.far_tests.get());
        ui.splice_list("cards", len + 1, 0, vec![badge_card(len + 1)]);
        feed_page::frame(&mut ui);
        ui.display_list();
        let landed = (ui.frame.totals.lifted - lifted, ui.frame.far_tests.get() - tests);
        // a scroll frame in the middle of the feed
        let feed = ui.select(".feed").unwrap()[0];
        let tests = ui.frame.far_tests.get();
        ui.set_scroll_offset(feed, 0.0, len as f32 * 44.0);
        ui.needs_render(feed_page::W, feed_page::H);
        ui.display_list();
        (landed.0, landed.1, ui.frame.far_tests.get() - tests)
    };
    let (small, large) = (run(10), run(500));
    println!("a card lands after 10 cards: {small:?}; after 500: {large:?} (work of the lists, tests in the display list, tests in a scroll frame)");
    assert_eq!(small.0, large.0, "the lists of lifted nodes follow a landing with the same work for 10 cards and for 500");
    // (the nodes on the path that the frame styled or laid out are looked
    // at: the new card and the nodes above it, in each update of the frame)
    assert!(small.0 <= 24, "{} for one card with two badges", small.0);
    // (a test per chunk of badges, at most 1004 / 16, and one per badge
    // of the chunks near the view: not one per badge)
    assert!(large.1 <= 1004 / 16 + 3 * 32, "{} tests of lifted nodes in the display list, for 1004 badges", large.1);
    assert!(large.2 <= 1004 / 16 + 3 * 32, "{} tests of lifted nodes in a scroll frame, for 1004 badges", large.2);
}
