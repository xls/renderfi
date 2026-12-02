//! A feed of cards as a ported web app builds it: a page with the HTML
//! preset, a `<repeat>` of cards with `<show>` parts, classes, inline
//! styles, `::before` and `::after`, positioned boxes, and the stylesheet
//! of an app (many rules for other screens, `:has()` rules, sibling
//! rules). A page of new rows lands with one `splice_list` at the end.
//! Each row is watched for coming into view (`on-intersect`).
//! A card has a `span` that holds a block (the note): such a span is a
//! block container, which is known only when its child is styled.
//!
//! Shared by `src/feed_landing_tests.rs` (counts of the style work) and
//! `tests/feed_landing.rs` (allocations). The file that includes it has
//! `Row`, `Ui` and `Value` in scope.

use super::{Row, Ui, Value};

pub const W: f32 = 393.0;
pub const H: f32 = 852.0;

/// The rules of the app's other screens: classes that the feed does not
/// use, and `:has()` rules.
const OTHER_RULES: usize = 300;
const HAS_RULES: usize = 30;
/// The parts of a row that are not shown.
const KINDS: usize = 45;

fn css() -> String {
    let mut s = String::from(
        r#"
html, body { margin: 0; font: 14px/20px sans-serif }
button { font: inherit; color: inherit; border: 0; background: none; padding: 0 }
.page { display: flex; flex-direction: column }
.menu { display: flex; flex-wrap: wrap; gap: 4px }
.menu-item { display: flex; gap: 2px; padding: 2px 4px }
.menu-dot { width: 4px; height: 4px; border-radius: 2px; background: #888 }
.feed { display: flex; flex-direction: column; gap: 12px }
.reel { display: block; position: relative }
.reel:first-child { margin-top: 0 }
.reel::after { content: ""; position: absolute; left: 0; right: 0; bottom: 0; height: 1px; background: #ddd }
.reel-stage { position: relative; overflow: hidden }
.cover { position: relative; display: flex; flex-direction: column; min-height: 200px; border-radius: 12px; --pad: 12px; padding: var(--pad) }
.cover--text { min-height: 120px }
.photo { position: absolute; inset: 0; z-index: -1; border-radius: inherit }
.pic { position: absolute; inset: 0; background: #334 }
.byline { display: flex; align-items: center; gap: 6px; font-size: 12px }
.byline b { font-weight: 600; border-color: var(--tone) }
.mark { position: relative; width: attr(data-size px, 20px); height: 20px; border-radius: 10px; background: #556 }
.open { display: flex; text-align: left }
.words { display: flex; flex-direction: column; gap: 4px }
.date { font-size: 11px; opacity: 0.8 }
.title { font-size: 18px; line-height: 22px; font-weight: 700 }
.title.is-long { font-size: 16px }
.deck { font-size: 13px }
.read { font-size: 12px; text-decoration: underline }
.counts { display: flex; gap: 8px; margin-top: 8px }
.count { display: inline-flex; align-items: center; gap: 4px; position: relative }
.count::before { content: ""; width: 8px; height: 8px; border-radius: 4px; background: currentColor }
.count + .count { margin-left: 4px }
.like--on { color: #c33 }
.send { margin-left: auto }
.feed:has(.reel-open) .reel { opacity: 0.5 }
:root:has(.feed) { min-width: 0 }
.page:has(.feed) > :not([data-section]) { min-width: 0 }
.reel:has(.cover:first-child) :is(.reel-stage, .words, .counts) { min-height: 0 }
.reel-stage:has(> .cover:not([inert]) .byline) .open { min-width: 0 }
[data-reel] { min-width: 0 }
[aria-label] { min-height: 0 }
button[type="button"] { cursor: pointer }
"#,
    );
    for k in 0..OTHER_RULES {
        s.push_str(&format!(".other-{k} {{ color: #{:06x} }}\n.other-{k} .inner-{k} > span {{ margin: {}px }}\n", k * 77, k % 7));
    }
    for k in 0..HAS_RULES {
        s.push_str(&format!(".sheet-{k}:has(.sheet-open-{k}) {{ display: none }}\n.panel-{k}:has(> .panel-on) .panel-body {{ height: {}px }}\n", k + 1));
        // (these ask where a child stands: any change of a child list can change the answer)
        s.push_str(&format!(".box-{k}:has(> .lead-{k}:first-child) {{ padding: 1px }}\n.field-{k}:has(+ .hint-{k}) {{ margin: 0 }}\n.list-{k}:has(.cell-{k}:empty) {{ gap: 0 }}\n"));
    }
    s
}

/// The markup of the page. The menu makes the document large, as the
/// document of an app's screen is.
pub fn page() -> String {
    let mut s = String::from("<!DOCTYPE html>\n<link rel=\"preset\" href=\"html\">\n<html><head><style>");
    s.push_str(&css());
    s.push_str("</style></head><body><div class=\"page\"><nav class=\"menu\">");
    for k in 0..70 {
        s.push_str(&format!("<a class=\"menu-item\" href=\"#\"><span class=\"menu-dot\"></span><span>Item {k}</span></a>"));
    }
    s.push_str(
        r#"</nav><div class="feed"><repeat each={feed.rows}>
<article class="reel">
  <div class="reel-stage" data-reel={item.id} on-click={item.tap} on-intersect="seen">
"#,
    );
    // (the kinds of card that no row of this feed is: a row of a real
    // feed has many parts that it does not show)
    for k in 0..KINDS {
        s.push_str(&format!("<show when={{item.kind == \"kind-{k}\"}}><div class=\"kind kind-{k}\"><span class=\"kind-name\">Kind {k}</span><b>{{item.age}}</b><i>and its words</i></div></show>"));
    }
    s.push_str(
        r#"
    <show when={item.hasHero}>
      <div class="cover" --tone={item.bg} style={"background: " + item.bg + "; color: " + item.ink}>
        <div class="photo"><div class="pic" style="position: absolute; inset: 0px; width: 100%; height: 100%; border-radius: inherit; pointer-events: none"></div></div>
        <div class="byline"><show when={item.hasPic}><span class="mark" data-size="20" style="flex: none; overflow: hidden"></span></show><span>{item.show}</span><b>{item.age}</b></div>
        <button type="button" class="open" aria-label={item.title}>
          <span class="words">
            <span class="date">{item.age}</span>
            <span class={["title", item.long && "is-long"]}>{item.title}</span>
            <show when={item.hasDeck}><span class="deck">{item.deck}</span></show>
            <span class="read">Read the story</span>
          </span>
        </button>
        <span><div class="note"><b>{item.show}</b><i>said</i><span>{item.age}</span></div></span>
        <span class="counts">
          <button type="button" class={["count like", item.liked && "like--on"]} aria-pressed={item.liked ? "true" : "false"}><b>{item.likes}</b></button>
          <show when={item.talk}><button type="button" class="count comment"><span>{item.comments}</span></button></show>
          <button type="button" class="send"><span>Send</span></button>
        </span>
      </div>
    </show>
    <show when={!item.hasHero}>
      <div class="cover cover--text" style={"background: " + item.bg + "; color: " + item.ink}>
        <div class="byline"><span>{item.show}</span><b>{item.age}</b></div>
        <button type="button" class="open" aria-label={item.title}>
          <span class="words"><span class={["title", item.long && "is-long"]}>{item.title}</span><span class="read">Read the story</span></span>
        </button>
      </div>
    </show>
  </div>
</article>
</repeat></div></div></body></html>"#,
    );
    s
}

/// The rows `from .. from + n` of the feed. They differ as the stories of
/// a feed do: with or without a picture, a deck, a long title, a like.
pub fn rows(from: usize, n: usize) -> Vec<Row> {
    (from..from + n)
        .map(|i| {
            // (the kinds of story come round every 12 rows)
            let (flag, k) = (|on: bool| Value::Bool(on), i % 12);
            Row::new(format!("story-{i}"))
                .with("id", format!("s{i}"))
                .with("kind", "story")
                .with("tap", format!("tap:{i}"))
                .with("hasHero", flag(k % 4 != 3))
                .with("hasPic", flag(k.is_multiple_of(3)))
                .with("hasDeck", flag(k.is_multiple_of(2)))
                .with("long", flag(k.is_multiple_of(6)))
                .with("liked", flag(k.is_multiple_of(4)))
                .with("talk", flag(k % 2 == 1))
                .with("bg", format!("#{:06x}", 0x203040 + i * 0x010203))
                .with("ink", "#ffffff")
                .with("show", format!("Show {}", i % 9))
                .with("age", format!("{} h", i % 23 + 1))
                .with("title", format!("The story number {i} of the feed"))
                .with("deck", format!("What happened in story {i}, in a line or two of text."))
                .with("likes", Value::Int(i as i64 * 3))
                .with("comments", Value::Int(i as i64))
        })
        .collect()
}

/// A `Ui` that shows the page with `len` rows in the feed, at rest.
pub fn feed(len: usize) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    ui.set_list("feed.rows", rows(0, len));
    let root = ui.load_markup(&page()).unwrap_or_else(|e| panic!("the page: {e:#?}"));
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

/// `n` new rows land at the end of the feed, and the frame that shows them.
pub fn land(ui: &mut Ui, len: usize, n: usize) {
    ui.splice_list("feed.rows", len, 0, rows(len, n));
    frame(ui);
}
