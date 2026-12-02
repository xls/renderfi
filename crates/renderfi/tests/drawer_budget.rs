//! The budget of the style pass on a large page, as a React app ports it:
//! a feed of stories in the HTML preset, with the sheets of such an app.
//! The sheets have rules that look far: a class on `html`, `:has()` on the
//! root, `::before` under a `:has()`, `:first-child`, `:nth-child()`, `+`
//! and `~`. The tests fail when a small change styles the page again.
//!
//! The limits are counts, so they hold on any machine:
//! - a drawer that opens (a class on `html`, a `<show>` next to the page
//!   that gets its nodes) styles the drawer, not the page;
//! - new stories at the end of the feed style the new stories;
//! - an icon that arrives under a new name styles the nodes that asked
//!   for it, and matches no selector.
//!
//! After each change the page is compared with the same page made from
//! nothing.
//!
//!   cargo test --release -p renderfi --test drawer_budget -- --nocapture

use renderfi::{Row, Ui};

const W: f32 = 393.0;
const H: f32 = 852.0;
const STORIES: usize = 150;

const STYLE: &str = r#"
:root { --space: 4px; --ink: #e8e8e8; --fill: #20242c; --line: #3a3f4a }
html { height: 100% }
body { margin: 0; height: 100%; font: 14px sans-serif; color: var(--ink); background: var(--fill) }
.phone-body { position: relative; height: 100%; display: flex; flex-direction: column }
.screen-scroll { flex: 1; overflow-y: auto }
.chrome { height: 44px; display: flex; align-items: center; padding: 0 var(--space) }
.chrome--global::before { content: ""; position: absolute; inset: 0; opacity: 0; pointer-events: none }
.feed { display: flex; flex-direction: column; gap: var(--space) }
.reel { display: flex; flex-direction: column; padding: var(--space); border-bottom: 1px solid var(--line) }
.reel-stage { position: relative; height: 120px }
.reel-top { display: flex; gap: var(--space) }
.reel-foot { display: flex; gap: var(--space) }
.count { display: inline-flex; gap: 2px; font: inherit; color: inherit }
.icon { width: 16px; height: 16px }
.more { margin-top: var(--space) }
.bottomnav { height: 56px; display: flex }
.bn-item { flex: 1 }
.sheet-backdrop { position: absolute; inset: 0; z-index: 10; display: flex; flex-direction: column; justify-content: flex-end }
.sheet-scrim { position: absolute; inset: 0; background: #0008 }
.sheet-panel { position: relative; background: var(--fill); padding: var(--space) }
.menu-row { display: flex; gap: var(--space); width: 100% }
.menu-row-main { display: flex; flex-direction: column }
.menu-row-sub { font-size: 12px }

/* what a drawer changes on the web: a class on the root */
html.sheet-open { overflow: hidden }
html.sheet-recede .route { transform: scale(.93) }
html:not(.kb-up) .sheet-backdrop .sheet-panel { border-radius: 12px }
html:not(.kb-up) .sheet-backdrop .sheet-panel::after { display: none }
/* `:has()` on the root, also with a `::before` to the right of it */
html:has(.sheet-backdrop:not(.sheet-backdrop--leaving)) .chrome--global::before { opacity: 1; pointer-events: auto }
html.is-native:has(.bottomnav) .phone-body { padding-bottom: 0 }
:root:has(.pillnav) { --space: 6px }
.screen-scroll :has(.empty-wrap--page) { padding-bottom: 0 }
.reel-stage:has(> .reel-back) .reel-top { display: none }
/* places in the child list */
.inv > :first-child { text-transform: none }
.reel .page:first-child > .cover .open { background: none }
.reel:has(.page:first-child > .cover:not(.cover--text)) { min-height: 0 }
.tile:last-child .tile-foot { border: 0 }
.srow:nth-child(even) span { opacity: .8 }
.perk:nth-last-child(2) { margin: 0 }
.bn-item:first-child { padding-left: var(--space) }
.menu-row:last-child { border-bottom: 0 }
/* siblings */
.chrome-bare ~ .phone-body .sheet-backdrop { top: 0 }
.rail--arrive ~ :not(.slot) { opacity: 1 }
.rail--grow ~ .slot * { opacity: 1 }
.pinned > * + * { margin-left: -4px }
.cbx input:disabled ~ * { opacity: .55 }
"#;

const ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24"><circle cx="12" cy="12" r="9" fill="none" stroke="currentColor"/></svg>"#;

fn markup(icon: &str) -> String {
    let mut s = String::from("<!DOCTYPE html>\n<link rel=\"preset\" href=\"html\">\n<html class=\"is-native\"><head><style>");
    s.push_str(STYLE);
    s.push_str("</style></head><body><div class=\"phone-body\"><div class=\"chrome chrome--global\"><b>News</b></div>");
    s.push_str("<div class=\"route\"><div class=\"screen-scroll\"><div class=\"feed\"><repeat each={stories}>");
    s.push_str(&format!(
        r#"<article class="reel"><div class="reel-stage"><div class="reel-top"><b>{{item.title}}</b><span>{{item.when}}</span></div><p>{{item.words}} <a href="x">Read</a> on.</p></div>
  <div class="reel-foot"><button class="count like"><svg class="icon" src="{icon}"></svg><span>{{item.likes}}</span></button><button class="count"><svg class="icon" src="{icon}"></svg><span>{{item.talk}}</span></button><button class="count menu">More</button></div></article>"#
    ));
    s.push_str("</repeat><show when={more}><div class=\"more\">Loading more</div></show></div></div></div>");
    s.push_str("<div class=\"bottomnav\"><button class=\"bn-item\">Play</button><button class=\"bn-item\">News</button><button class=\"bn-item\">Shows</button></div>");
    // the drawer: next to the page, as a portal on the web
    s.push_str(
        r#"<show when={sheet}><div class="sheet-backdrop"><div class="sheet-scrim"></div><div class="sheet-panel" role="dialog">
  <button class="menu-row"><span class="menu-row-main"><span class="menu-row-label">Hide this story</span><span class="menu-row-sub">You see fewer like it</span></span></button>
  <button class="menu-row"><span class="menu-row-main"><span class="menu-row-label">More</span><span class="menu-row-sub">Other things to do</span></span></button>
</div></div></show>"#,
    );
    s.push_str("</div></body></html>");
    s
}

fn stories(n: usize) -> Vec<Row> {
    (0..n).map(|i| Row::new(format!("s{i}")).with("title", format!("Story {i}")).with("when", "2 h").with("words", "Some words about it.").with("likes", (i * 3) as i64).with("talk", i as i64)).collect()
}

/// The page with `n` stories, the drawer open or not, the "more" row or not.
fn page(icon: &str, n: usize, sheet: bool, more: bool) -> Ui {
    let mut ui = Ui::new();
    ui.set_time(0.0);
    ui.set_list("stories", stories(n));
    ui.set_data("sheet", sheet);
    ui.set_data("more", more);
    let root = ui.load_markup(&markup(icon)).unwrap_or_else(|e| panic!("the page: {e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(W, H);
    if sheet {
        // (after the first update: the preset has put its theme class on the root)
        let html = ui.select("html").unwrap()[0];
        ui.set_class(html, "sheet-open", true).unwrap();
    }
    for _ in 0..3 {
        ui.update(W, H);
    }
    ui
}

/// The nodes styled and matched by the updates of one frame.
fn frame(ui: &mut Ui) -> (usize, usize) {
    let s = ui.update(W, H);
    let rest = ui.update(W, H);
    assert_eq!((rest.styled, rest.matched), (0, 0), "a second update of the same frame styles nothing");
    (s.styled, s.matched)
}

#[test]
fn a_drawer_that_opens_styles_the_drawer_not_the_page() {
    let mut ui = page("", STORIES, false, true);
    let nodes = ui.update(W, H).nodes;
    assert!(nodes > STORIES * 15, "the page has {nodes} nodes");
    let html = ui.select("html").unwrap()[0];
    for round in 0..3 {
        // open: the class on the root, and the drawer's nodes come
        ui.set_class(html, "sheet-open", true).unwrap();
        ui.set_data("sheet", true);
        let (styled, matched) = frame(&mut ui);
        println!("open {round}: styled {styled}, matched {matched} of {nodes} nodes");
        // the drawer has about 20 nodes; with them the root, the body (its
        // overflow goes to the root), the bar with the `::before` of the
        // `:has()` rule and the few boxes the rules reach
        assert!(styled <= 60, "{styled} nodes styled when the drawer opens (the page has {nodes})");
        assert!(matched <= 60, "{matched} nodes matched when the drawer opens (the page has {nodes})");
        assert_eq!(ui.dump_tree(), page("", STORIES, true, true).dump_tree(), "the page with the drawer open is not the page made from nothing");
        // close
        ui.set_class(html, "sheet-open", false).unwrap();
        ui.set_data("sheet", false);
        let (styled, matched) = frame(&mut ui);
        println!("close {round}: styled {styled}, matched {matched}");
        assert!(styled <= 30 && matched <= 30, "{styled} nodes styled, {matched} matched when the drawer closes");
    }
    assert_eq!(ui.dump_tree(), page("", STORIES, false, true).dump_tree(), "the page with the drawer closed is not the page made from nothing");
}

#[test]
fn new_stories_style_the_new_stories() {
    let mut ui = page("", STORIES, false, true);
    let nodes = ui.update(W, H).nodes;
    // a page of stories lands: ten more rows, and the "more" row goes
    ui.set_list("stories", stories(STORIES + 10));
    ui.set_data("more", false);
    let (styled, matched) = frame(&mut ui);
    println!("ten more stories: styled {styled}, matched {matched} of {nodes} nodes");
    // a story has about 20 nodes
    assert!(styled <= 10 * 30, "{styled} nodes styled for ten new stories (the page has {nodes})");
    assert!(matched <= 10 * 30, "{matched} nodes matched for ten new stories (the page has {nodes})");
    assert_eq!(ui.dump_tree(), page("", STORIES + 10, false, false).dump_tree(), "the page after the new stories is not the page made from nothing");
}

#[test]
fn an_icon_that_arrives_styles_the_nodes_that_asked_for_it() {
    // every story asks for an icon that is not there yet
    let mut ui = page("icons/dot.svg", STORIES, false, true);
    let nodes = ui.update(W, H).nodes;
    ui.take_warnings();
    ui.add_svg("icons/dot.svg", ICON).unwrap();
    let (styled, matched) = frame(&mut ui);
    println!("the icon arrives: styled {styled}, matched {matched} of {nodes} nodes");
    // two svg nodes a story get their picture; no selector sees a change
    assert!(styled <= STORIES * 2 + 4, "{styled} nodes styled when the icon arrives (the page has {nodes})");
    assert_eq!(matched, 0, "an icon that arrives changes what no selector sees");
    // the same page with the icon there from the start
    let mut fresh = Ui::new();
    fresh.set_time(0.0);
    fresh.add_svg("icons/dot.svg", ICON).unwrap();
    fresh.set_list("stories", stories(STORIES));
    fresh.set_data("sheet", false);
    fresh.set_data("more", true);
    let root = fresh.load_markup(&markup("icons/dot.svg")).unwrap();
    fresh.set_root(root).unwrap();
    fresh.update(W, H);
    assert_eq!(ui.dump_tree(), fresh.dump_tree(), "the page after the icon arrived is not the page with the icon from the start");
    // a second icon of the same name: a picture that replaces one may show anywhere
    ui.add_svg("icons/dot.svg", ICON).unwrap();
    assert_eq!(ui.update(W, H).styled, nodes, "a replaced picture styles the page");
}
