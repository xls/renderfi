//! A feed of cards as a ported social app builds it (gap 523 of the Litty
//! port): the HTML preset, a `<repeat>` of cards bound to a list, each card
//! with pictures, text, nested flex rows, a grid of pictures, positioned
//! parts, a nested `<repeat>` of comments (a list in each row) and about
//! 190 nodes. The sheet has rules that read the place of a card
//! (`:first-child`, `:nth-child(odd)`, `:last-child`, `+`). A page of 20
//! cards lands with one `splice_list`.
//!
//! The feed comes in three forms ([`Form`]): a plain repeat, cards with
//! `content-visibility: auto`, and a virtual repeat.
//!
//! Shared by `examples/feed_bench.rs` (the times) and
//! `src/list_splice_tests.rs` (a splice against a full build). The file
//! that includes it has `Row`, `Ui` and `Value` in scope.

#![allow(dead_code)]

use super::{Row, Ui, Value};

pub const W: f32 = 393.0;
pub const H: f32 = 852.0;
/// Cards in a page.
pub const PAGE: usize = 20;
/// Comments under a card.
pub const COMMENTS: usize = 5;
/// Pictures in a card.
const TILES: usize = 4;
/// Tags of a card.
const TAGS: usize = 6;

const CSS: &str = r#"
html, body { margin: 0; font: 14px/20px sans-serif; background: #f4f5f7; color: #111 }
button { font: inherit; color: inherit; border: 0; background: none; padding: 0 }
p { margin: 0 }
.app { display: flex; flex-direction: column }
.top { position: sticky; top: 0; display: flex; align-items: center; gap: 8px; padding: 8px 12px; background: #fff; z-index: 2 }
.top .logo { width: 28px; height: 28px; border-radius: 8px; background: #e33 }
.top .search { flex: 1; height: 32px; border-radius: 16px; background: #eee }
.feed { display: flex; flex-direction: column; gap: 10px; padding: 10px 0 }
.card { display: flex; flex-direction: column; gap: 8px; background: #fff; padding: 12px; border-radius: 14px; margin: 0 8px; box-shadow: 0 1px 2px rgba(0,0,0,0.15) }
.card:first-child { margin-top: 4px }
.card:nth-child(odd) .head { background: #fafafa }
.card:last-child { margin-bottom: 40px }
.card + .card { border-top: 1px solid #eee }
.card.is-ad { background: #fffbe6 }
.head { display: flex; align-items: center; gap: 8px; border-radius: 8px }
.avatar { width: 40px; height: 40px; border-radius: 20px; object-fit: cover; flex: none; background: #ccd }
.who { display: flex; flex-direction: column; flex: 1; min-width: 0 }
.who .name { font-weight: 700; white-space: nowrap; overflow: hidden; text-overflow: ellipsis }
.who .handle { color: #667; font-size: 12px }
.ago { color: #889; font-size: 12px }
.more { display: flex; gap: 3px; padding: 6px }
.more i { width: 4px; height: 4px; border-radius: 2px; background: #889 }
.title { font-size: 17px; line-height: 22px; font-weight: 700 }
.text { color: #333 }
.media { display: grid; grid-template-columns: 1fr 1fr; gap: 4px; border-radius: 10px; overflow: hidden }
.tile { position: relative; margin: 0; aspect-ratio: 4 / 3; background: #dde }
.tile img { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: cover }
.tile figcaption { position: absolute; left: 6px; bottom: 6px; padding: 2px 6px; border-radius: 6px; background: rgba(0,0,0,0.5); color: #fff; font-size: 11px }
.tile:first-child { grid-column: span 2 }
.tags { display: flex; flex-wrap: wrap; gap: 6px; list-style: none; margin: 0; padding: 0 }
.tag { display: flex; gap: 2px; padding: 2px 8px; border-radius: 10px; background: #eef; font-size: 12px }
.tag .hash { color: #66a }
.stats { display: flex; justify-content: space-between; color: #667; font-size: 12px }
.stats span + span::before { content: "· " }
.actions { display: flex; border-top: 1px solid #eee; padding-top: 6px }
.act { flex: 1; display: flex; align-items: center; justify-content: center; gap: 6px; padding: 6px 0; border-radius: 8px }
.act:hover { background: #f0f0f0 }
.act .icon { position: relative; width: 18px; height: 18px }
.act .icon i { position: absolute; inset: 3px; border-radius: 4px; border: 2px solid currentColor }
.act .icon i + i { inset: 7px; border-radius: 2px; background: currentColor }
.act.on { color: #e33 }
.act .n { font-variant-numeric: tabular-nums; color: #667 }
.comments { display: flex; flex-direction: column; gap: 8px }
.comment { display: flex; gap: 8px }
.comment:last-child .c-body { border-bottom: 0 }
.c-av { width: 28px; height: 28px; border-radius: 14px; flex: none; background: #ccd }
.c-body { display: flex; flex-direction: column; gap: 2px; flex: 1; min-width: 0; padding: 6px 10px; border-radius: 12px; background: #f2f3f5 }
.c-head { display: flex; gap: 6px; align-items: baseline }
.c-head b { font-size: 13px }
.c-head span { color: #889; font-size: 11px }
.c-acts { display: flex; gap: 12px; font-size: 12px; color: #667 }
.reply { display: flex; align-items: center; gap: 8px }
.reply .box { flex: 1; height: 32px; border-radius: 16px; background: #f0f1f3; padding: 0 12px; display: flex; align-items: center; color: #889 }
"#;

/// The markup of one card. `item` is the row.
fn card() -> String {
    let mut s = String::from(
        r#"<article class={["card", item.ad && "is-ad"]} data-id={item.id}>
  <header class="head">
    <img class="avatar" src={item.avatar} alt="">
    <div class="who"><span class="name">{item.name}</span><span class="handle">@{item.handle}</span></div>
    <time class="ago">{item.age}</time>
    <button type="button" class="more" aria-label="More"><i></i><i></i><i></i></button>
  </header>
  <div class="body"><p class="title">{item.title}</p><p class="text">{item.text}</p></div>
  <div class="media">
"#,
    );
    for t in 0..TILES {
        s.push_str(&format!("    <figure class=\"tile\"><img src={{item.photo{t}}} alt=\"\"><figcaption>{{item.cap{t}}}</figcaption></figure>\n"));
    }
    s.push_str("  </div>\n  <ul class=\"tags\">\n");
    for t in 0..TAGS {
        s.push_str(&format!("    <li class=\"tag\"><span class=\"hash\">#</span><span>{{item.tag{t}}}</span></li>\n"));
    }
    s.push_str(
        r#"  </ul>
  <div class="stats"><span>{item.likes} likes</span><span>{item.ncomments} comments</span><span>{item.shares} shares</span></div>
  <div class="actions">
    <button type="button" class={["act", item.liked && "on"]}><span class="icon"><i></i><i></i></span><span class="label">Like</span><span class="n">{item.likes}</span></button>
    <button type="button" class="act"><span class="icon"><i></i><i></i></span><span class="label">Comment</span><span class="n">{item.ncomments}</span></button>
    <button type="button" class="act"><span class="icon"><i></i><i></i></span><span class="label">Share</span><span class="n">{item.shares}</span></button>
    <button type="button" class="act"><span class="icon"><i></i><i></i></span><span class="label">Save</span></button>
  </div>
  <section class="comments"><repeat each={item.comments}>
    <div class="comment"><img class="c-av" src={item.avatar} alt=""><div class="c-body"><div class="c-head"><b>{item.name}</b><span>{item.age}</span></div><p>{item.text}</p><div class="c-acts"><button type="button">Like</button><button type="button">Reply</button><span>{item.likes}</span></div></div></div>
  </repeat></section>
  <div class="reply"><img class="c-av" src={item.me} alt=""><div class="box">Write a comment</div><button type="button" class="act"><span class="icon"><i></i><i></i></span></button></div>
</article>"#,
    );
    s
}

/// How the feed is made.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Form {
    /// A plain `<repeat>`: every card has its nodes, styles and boxes.
    Plain,
    /// The cards have `content-visibility: auto`: a card out of view is
    /// neither styled inside nor laid out (`contain-intrinsic-size`).
    Skip,
    /// A virtual `<repeat>` (`virtual estimate-size="700"`): only the
    /// cards near the view have nodes.
    Virtual,
}

impl Form {
    pub const ALL: [Form; 3] = [Form::Plain, Form::Skip, Form::Virtual];
    pub fn name(self) -> &'static str {
        match self {
            Form::Plain => "plain",
            Form::Skip => "content-visibility",
            Form::Virtual => "virtual",
        }
    }
}

/// The page: a bar and the feed. `intrinsic`: the `contain-intrinsic-size`
/// of the cards in [`Form::Skip`] (`auto 700px` in the bench).
pub fn page(form: Form, intrinsic: &str) -> String {
    let (css, attrs) = match form {
        Form::Plain => (String::new(), ""),
        Form::Skip => (format!(".card {{ content-visibility: auto; contain-intrinsic-size: {intrinsic} }}"), ""),
        Form::Virtual => (String::new(), r#" virtual estimate-size="700""#),
    };
    format!(
        r#"<!DOCTYPE html>
<link rel="preset" href="html">
<html><head><style>{CSS}{css}</style></head><body><div class="app">
<nav class="top"><div class="logo"></div><div class="search"></div></nav>
<main class="feed"><repeat each={{feed.rows}}{attrs}>
{}
</repeat></main></div></body></html>"#,
        card()
    )
}

/// The card `i`. Cards differ as the posts of a feed do: an ad, a like,
/// one to three lines of text.
pub fn row(i: usize) -> Row {
    let mut r = Row::new(format!("c{i}"))
        .with("id", format!("c{i}"))
        .with("ad", Value::Bool(i % 7 == 3))
        .with("liked", Value::Bool(i.is_multiple_of(3)))
        .with("avatar", format!("pic/a{}.jpg", i % 11))
        .with("me", "pic/me.jpg")
        .with("name", format!("Person number {i} with a name"))
        .with("handle", format!("person{i}"))
        .with("age", format!("{} h", i % 23 + 1))
        .with("title", format!("The story number {i} of the feed, as a title that may wrap"))
        .with("text", "Some words of the post, in a sentence or two, which wrap over a few lines of the card as a post does. ".repeat(1 + i % 3))
        .with("likes", Value::Int(i as i64 * 7 % 1000))
        .with("ncomments", Value::Int(i as i64 % 40))
        .with("shares", Value::Int(i as i64 % 13));
    for t in 0..TILES {
        r = r.with(format!("photo{t}"), format!("pic/p{}.jpg", (i + t) % 17)).with(format!("cap{t}"), format!("Picture {t}"));
    }
    for t in 0..TAGS {
        r = r.with(format!("tag{t}"), format!("topic{}", (i * 3 + t) % 29));
    }
    r
}

/// The comments of card `i`.
pub fn comments(i: usize) -> Vec<Row> {
    (0..COMMENTS)
        .map(|c| {
            Row::new(format!("m{c}"))
                .with("avatar", format!("pic/a{}.jpg", (i + c) % 11))
                .with("name", format!("Friend {}", (i + c) % 50))
                .with("age", format!("{} m", (i * 5 + c) % 60))
                .with("text", format!("A comment of {} words on post {i}.", 3 + c))
                .with("likes", Value::Int(((i + c) % 9) as i64))
        })
        .collect()
}

/// Put the cards `ids` in at `index` (taking out `remove` cards there), as
/// a feed does when a page lands: the comments of each new card, then one
/// `splice_list`.
pub fn splice(ui: &mut Ui, index: usize, remove: usize, ids: &[usize]) {
    for &i in ids {
        ui.set_list(&format!("feed.rows.c{i}.comments"), comments(i));
    }
    ui.splice_list("feed.rows", index, remove, ids.iter().map(|&i| row(i)).collect());
}

/// A `Ui` with the cards `ids`, at rest.
pub fn feed_of(form: Form, intrinsic: &str, ids: &[usize]) -> Ui {
    feed_with(form, intrinsic, ids, ids.iter().map(|&i| row(i)).collect())
}

/// A `Ui` with the cards `ids` made of `rows`, at rest.
pub fn feed_with(form: Form, intrinsic: &str, ids: &[usize], rows: Vec<Row>) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    for &i in ids {
        ui.set_list(&format!("feed.rows.c{i}.comments"), comments(i));
    }
    ui.set_list("feed.rows", rows);
    let root = ui.load_markup(&page(form, intrinsic)).unwrap_or_else(|e| panic!("the page: {e:#?}"));
    ui.set_root(root).unwrap();
    for _ in 0..4 {
        frame(&mut ui);
    }
    ui
}

/// One frame, as an app loop runs it.
pub fn frame(ui: &mut Ui) {
    ui.needs_render(W, H);
    ui.take_actions();
    let _ = ui.prepare_frame(W, H);
}
