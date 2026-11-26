//! The components example (examples/components): three cards made from one
//! markup component (card.rfml), which uses another (badge.rfml). Shared by
//! `cargo run -p renderfi --example components` and its test, so there is
//! one copy of this code.
#![allow(dead_code)]

use renderfi::{Action, DirAssets, NodeId, Ui};

/// The folder of this example.
pub fn dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/components")
}

/// Load the page. Files come from the folder, so editing card.rfml while
/// the app runs changes every card (hot reload).
pub fn open(ui: &mut Ui) -> NodeId {
    ui.set_assets(DirAssets::new(dir()));
    let root = ui.load_markup_file("main.rfml").unwrap_or_else(|e| panic!("main.rfml: {e:?}"));
    ui.set_root(root).unwrap();
    root
}

/// What the app does with an action of the page. The cards' "Visit"
/// badges send `planet.visit` with the card as the node: one handler for
/// all cards, and the card says which planet.
pub fn action(ui: &mut Ui, a: &Action) -> Option<String> {
    match (&*a.name, a.event) {
        ("planet.visit", "click") => {
            let title = ui.get(a.node, "title").ok()?.as_str()?.to_string();
            // choose this card: :host(.chosen) in card.rfml shows it
            for card in ui.select("card").ok()? {
                let _ = ui.set_class(card, "chosen", card == a.node);
            }
            Some(format!("visit {title}"))
        }
        ("planet.photos", "click") => Some("photos".into()),
        _ => None,
    }
}
