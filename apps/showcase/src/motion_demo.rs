//! The code behind the demos of motion between states
//! (`assets/demos/layout/presence.rfml`, `assets/demos/transitions/view.rfml`).
//! The motion itself is CSS; the code only changes the data or the
//! classes, as a React app changes its state.
//!
//! | action | what it does |
//! |---|---|
//! | `presence.add` | a new row at the end of the list `presence` |
//! | `presence.shuffle` | the rows in another order |
//! | `presence.remove:KEY` | the row KEY leaves the list (it fades out with `:exiting`) |
//! | `view.open` | a view transition: the card opens, or closes again |

use renderfi::{Action, NodeId, Row, Ui};

/// The rows of the list when the demo opens.
const START: [&str; 4] = ["Apples", "Pears", "Plums", "Cherries"];
const MORE: [&str; 8] = ["Figs", "Dates", "Limes", "Kiwis", "Grapes", "Melons", "Peaches", "Mangos"];

fn row(key: &str, label: &str) -> Row {
    Row::new(key).with("label", label).with("remove", format!("presence.remove:{key}"))
}

/// The rows of the list now: (key, label).
fn rows(ui: &Ui) -> Vec<(String, String)> {
    ui.list_keys("presence").iter().map(|k| (k.clone(), ui.data(&format!("presence.{k}.label")).and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default())).collect()
}

fn set(ui: &mut Ui, rows: &[(String, String)]) {
    ui.set_list("presence", rows.iter().map(|(k, l)| row(k, l)).collect());
}

/// The demo was built: its list gets its first rows.
pub fn fill(ui: &mut Ui, root: NodeId) {
    if !crate::feature_demo::with_class(ui, root, "l-presence").is_empty() {
        ui.set_list("presence", START.iter().enumerate().map(|(i, l)| row(&format!("r{i}"), l)).collect());
    }
}

/// The demos' actions. True when it was one.
pub fn handle(ui: &mut Ui, a: &Action) -> bool {
    let name = &*a.name;
    if let Some(key) = name.strip_prefix("presence.remove:") {
        if a.event == "click" {
            let mut list = rows(ui);
            list.retain(|(k, _)| k != key);
            set(ui, &list);
        }
        return true;
    }
    match (name, a.event) {
        ("presence.add", "click") => {
            let mut list = rows(ui);
            let n = (0..).find(|i| !list.iter().any(|(k, _)| *k == format!("r{i}"))).unwrap_or(0);
            list.push((format!("r{n}"), MORE[n % MORE.len()].to_string()));
            set(ui, &list);
        }
        ("presence.shuffle", "click") => {
            let mut list = rows(ui);
            // (a turn of the list and a swap: always another order)
            list.rotate_left(1);
            if list.len() > 2 {
                list.swap(0, 2);
            }
            set(ui, &list);
        }
        ("view.open", "click") => open_card(ui, a.node),
        _ => return false,
    }
    true
}

// region: view-transition
/// A click on a card: it opens into the large view, or closes again. The
/// change is made inside the view transition, so the card morphs from its
/// old box to its new one (its `view-transition-name`) and the rest of the
/// window cross-fades.
fn open_card(ui: &mut Ui, card: NodeId) {
    let cards: Vec<NodeId> = ui.context().node(card).and_then(|n| n.parent).and_then(|p| ui.context().node(p)).map(|p| p.children.clone()).unwrap_or_default();
    ui.start_view_transition(|ui| {
        let open = !ui.has_class(card, "open");
        for n in cards {
            let _ = ui.set_class(n, "open", open && n == card);
        }
    });
}
// endregion
