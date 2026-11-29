//! Virtual lists: a feed of rows of any height that loads more at the end,
//! a chat that sticks to its end, a grid of lanes, and going to a row that
//! has no nodes yet, as used in docs/guide/virtual-lists.md. Input is
//! simulated: nothing waits and no window opens.
//!
//!   cargo run --release -p renderfi --example guide_virtual

use renderfi::{NodeId, Row, ScrollAlign, ScrollBehavior, ScrollToIndex, Ui};

pub fn main() {
    feed();
    chat();
    grid();
}

fn ui_with(markup: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui
}

// region: feed
/// A feed: posts of any height. Only the posts near the view have nodes;
/// they are measured as they come, and the others count as 120 px.
/// `on-end-reached` asks for more when the view comes near the end.
const FEED: &str = r##"
<box style="flex-direction: column; width: 360; height: 480; overflow: scroll">
  <repeat id="feed" each={posts} virtual estimate-size="120" on-end-reached="feed.more">
    <box class="post" role="listitem" style="flex-direction: column; padding: 8; gap: 4">
      <text style="font-weight: bold">{item.author}</text>
      <text>{item.body}</text>
    </box>
  </repeat>
</box>"##;

/// Rows `from..to` of the feed (an app reads them from a server).
fn posts(from: usize, to: usize) -> Vec<Row> {
    (from..to).map(|i| Row::new(format!("p{i}")).with("author", format!("Author {}", i % 17)).with("body", "word ".repeat(5 + i * 13 % 80))).collect()
}

/// The app's loop: after each update, the actions; `end-reached` puts
/// the next page at the end of the list.
fn feed_actions(ui: &mut Ui) {
    for a in ui.take_actions() {
        if &*a.name == "feed.more" && a.event == "end-reached" {
            let have = ui.list_keys("posts").len();
            ui.splice_list("posts", have, 0, posts(have, have + 50));
        }
    }
}
// endregion

fn feed() {
    let mut ui = ui_with(FEED);
    ui.set_list("posts", posts(0, 50));
    ui.update(400.0, 600.0);
    feed_actions(&mut ui);
    let feed = ui.find("feed").unwrap();
    // read to the end: a page comes, and again
    for _ in 0..3 {
        let last = ui.list_keys("posts").len() - 1;
        ui.scroll_to_index(feed, last, ScrollToIndex { align: ScrollAlign::End, behavior: ScrollBehavior::Instant, focus: false });
        for _ in 0..3 {
            ui.update(400.0, 600.0);
        }
        feed_actions(&mut ui);
    }
    assert_eq!(ui.list_keys("posts").len(), 200);
    let range = ui.virtual_range(feed).unwrap();
    assert!(range.built_last - range.built_first < 40, "{range:?}");
}

// region: chat
/// A chat: it starts at the end and stays there while new messages come,
/// as long as the view is at the end. Older messages put in at the start
/// (`on-start-reached`) do not move what the user reads.
const CHAT: &str = r##"
<box style="flex-direction: column; width: 320; height: 400; overflow: scroll">
  <repeat id="chat" each={messages} virtual stick-to-end on-start-reached="chat.older">
    <box class={["msg", item.who]} style="padding: 4 8"><text>{item.text}</text></box>
  </repeat>
</box>"##;
// endregion

fn chat() {
    let mut ui = ui_with(CHAT);
    let msg = |i: i64| Row::new(format!("m{}", i + 1000)).with("who", if i % 2 == 0 { "me" } else { "them" }).with("text", format!("Message {i}"));
    ui.set_list("messages", (0..100).map(msg).collect());
    for _ in 0..3 {
        ui.update(400.0, 400.0);
    }
    let chat = ui.find("chat").unwrap();
    assert_eq!(ui.virtual_range(chat).unwrap().last, 100, "it starts at the end");
    ui.splice_list("messages", 100, 0, vec![msg(100)]);
    for _ in 0..3 {
        ui.update(400.0, 400.0);
    }
    assert_eq!(ui.virtual_range(chat).unwrap().last, 101, "a new message shows");
}

// region: grid
/// A photo grid: as many lanes as fit, each at least 120 px wide, lines
/// 130 px apart (`gap` of the repeat). Only the lines near the view have
/// nodes.
const GRID: &str = r##"
<box style="flex-direction: column; width: 520; height: 400; overflow: scroll">
  <repeat id="photos" each={photos} item-size="120" lane-size="120" style="gap: 10">
    <box class="photo" style="border-radius: 6; background-color: #345"><text>{item.title}</text></box>
  </repeat>
</box>"##;
// endregion

// region: jump
/// Go to row `index`, also one that has no nodes yet, and give it the
/// focus. Rows that are measured on the way move the target; the scroll
/// follows them until it rests on the row.
pub fn jump(ui: &mut Ui, list: NodeId, index: usize) {
    ui.scroll_to_index(list, index, ScrollToIndex { align: ScrollAlign::Center, behavior: ScrollBehavior::Smooth, focus: true });
}
// endregion

fn grid() {
    let mut ui = ui_with(GRID);
    ui.set_list("photos", (0..10_000).map(|i| Row::new(format!("i{i}")).with("title", format!("Photo {i}"))).collect());
    for _ in 0..3 {
        ui.update(600.0, 400.0);
    }
    let photos = ui.find("photos").unwrap();
    let range = ui.virtual_range(photos).unwrap();
    // (520 + 10) / (120 + 10) = 4 lanes
    assert_eq!(range.total_size, 2500.0 * 130.0 - 10.0);
    jump(&mut ui, photos, 9_000);
    ui.set_reduced_motion(true);
    for _ in 0..4 {
        ui.update(600.0, 400.0);
    }
    let range = ui.virtual_range(photos).unwrap();
    assert!((range.first..range.last).contains(&9_000), "{range:?}");
}
