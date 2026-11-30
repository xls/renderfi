//! The code behind the virtual list demos
//! (`assets/demos/scrolling/virtual-list.rfml`, `assets/demos/scrolling/chat.rfml`).
//! The lists are markup (`<repeat virtual>`); the code only gives the
//! rows and acts on the buttons and the list events, as a React app with
//! TanStack Virtual or react-virtuoso would.
//!
//! | action | what it does |
//! |---|---|
//! | `vlist.go` | scroll to a row far down that has no nodes yet, and focus it |
//! | `vlist.top` | back to the first row, smooth |
//! | `chat.send` | a new message at the end: the view stays at the end |
//! | `chat.older` (start-reached) | 20 older messages at the start: the view stays on what it showed |

use renderfi::{Action, NodeId, Row, ScrollAlign, ScrollBehavior, ScrollToIndex, Ui};

/// Rows of the long list.
const COUNT: usize = 100_000;
const WORDS: [&str; 12] = ["render", "layout", "signal", "glyph", "shader", "vertex", "keyed", "anchor", "window", "measure", "repeat", "scroll"];

/// Row `i` of the long list: a group header every 100 rows, the others
/// with one to four lines of text.
fn list_row(i: usize) -> Row {
    let key = format!("r{i}");
    if i.is_multiple_of(100) {
        return Row::new(key).with("head", true).with("title", format!("Rows {} to {}", i + 1, i + 100)).with("text", "");
    }
    let n = 3 + (i * 7919) % 30;
    let text: Vec<&str> = (0..n).map(|k| WORDS[(i + k * 5) % WORDS.len()]).collect();
    Row::new(key).with("head", false).with("title", format!("Row {}", i + 1)).with("text", text.join(" "))
}

fn message(n: i64) -> Row {
    let mine = n % 3 == 0;
    let words = 2 + (n.unsigned_abs() as usize * 31) % 18;
    let text: Vec<&str> = (0..words).map(|k| WORDS[(n.unsigned_abs() as usize + k) % WORDS.len()]).collect();
    Row::new(format!("m{}", n + 100_000)).with("who", if mine { "me" } else { "them" }).with("text", format!("{}: {}", n, text.join(" ")))
}

/// The demo was built: its lists get their rows.
pub fn fill(ui: &mut Ui, root: NodeId) {
    // (the rows of a demo that is not shown are given back: the long list
    // holds about 90 MB of data)
    if !crate::feature_demo::with_class(ui, root, "s-virtual").is_empty() {
        ui.set_list("vlist", (0..COUNT).map(list_row).collect());
    } else {
        ui.set_list("vlist", Vec::new());
    }
    if !crate::feature_demo::with_class(ui, root, "s-chat").is_empty() {
        ui.set_list("chat", (0..40).map(message).collect());
        ui.set_data("chat.first", 0);
        ui.set_data("chat.next", 40);
    } else {
        ui.set_list("chat", Vec::new());
    }
}

/// The repeat of the list that `node` is in (a button next to it).
fn list_near(ui: &Ui, node: NodeId, class: &str) -> Option<NodeId> {
    let mut cur = Some(node);
    while let Some(n) = cur {
        if let Some(found) = crate::feature_demo::with_class(ui, n, class).first() {
            return Some(*found);
        }
        cur = ui.context().node(n).and_then(|x| x.parent);
    }
    None
}

/// The demos' actions. True when it was one.
pub fn handle(ui: &mut Ui, a: &Action) -> bool {
    match (&*a.name, a.event) {
        ("vlist.go", "click") => {
            if let Some(list) = list_near(ui, a.node, "rows") {
                ui.scroll_to_index(list, 87_654, ScrollToIndex { align: ScrollAlign::Center, behavior: ScrollBehavior::Smooth, focus: true });
            }
        }
        ("vlist.top", "click") => {
            if let Some(list) = list_near(ui, a.node, "rows") {
                ui.scroll_to_index(list, 0, ScrollToIndex { align: ScrollAlign::Start, behavior: ScrollBehavior::Smooth, focus: false });
            }
        }
        ("chat.send", "click") => {
            let n = ui.data("chat.next").and_then(|v| v.as_f32()).unwrap_or(0.0) as i64;
            let len = ui.list_keys("chat").len();
            ui.splice_list("chat", len, 0, vec![message(n)]);
            ui.set_data("chat.next", n + 1);
        }
        ("chat.older", "start-reached") => {
            let first = ui.data("chat.first").and_then(|v| v.as_f32()).unwrap_or(0.0) as i64;
            if first > -2000 {
                ui.splice_list("chat", 0, 0, (first - 20..first).map(message).collect());
                ui.set_data("chat.first", first - 20);
            }
        }
        ("vlist.range", "range") => {}
        _ => return false,
    }
    true
}
