//! A UI made in code, with no markup: docs/guide/howto-ui-without-markup.md.
//! A small form, a list and a button; every node is made with `ui.add`.
//!
//!   cargo run --release -p renderfi --example guide_code_only   # -> out/guide/code_only.png

#[path = "../tests/common/guide.rs"]
mod common;

use renderfi::{Action, Input, Modifiers, NodeId, PointerButton, Ui};

pub fn main() {
    let mut app = Shopping::new();
    for item in ["Milk", "Bread"] {
        app.type_and_add(item);
    }
    assert_eq!(app.items(), ["Milk", "Bread"]);
    app.ui.update(360.0, 240.0); // bindings follow their signals at the update
    assert_eq!(app.ui.get(app.status, "text").unwrap().as_str(), Some("Items: 2"));
    let first = app.rows[0];
    app.click(first); // a click on a row removes it
    assert_eq!(app.items(), ["Bread"]);
    std::fs::create_dir_all(common::out_dir()).unwrap();
    app.ui.render_to_image(&common::out_dir().join("code_only.png"), &renderfi::ImageOptions::new(360, 240)).expect("png");
    assert!(app.ui.take_warnings().is_empty());
}

// region: style
/// The look: a stylesheet as a string. Inline styles (`ui.add(.., css)`,
/// `ui.set_style`) work too, and win over it.
const STYLE: &str = "
    .app { flex-direction: column; gap: 8; padding: 16; background-color: #1d1f23; color: #d8dbe0 }
    .title { font-size: 18; font-weight: bold }
    .form { flex-direction: row; gap: 8 }
    .field { width: 200; height: 26; padding: 0 6; border-radius: 4; background-color: #111317 }
    .btn { padding: 4 12; border-radius: 4; background-color: #3c74d6; cursor: pointer }
    .btn:hover { background-color: #4a84e6 }
    .row { padding: 4 8; border-radius: 4; background-color: #2a2d34; cursor: pointer }
    .row:hover { background-color: #343842 }
    .status { color: #8a909a }
";
// endregion

// region: build
/// The app owns the `Ui` and keeps the handles of the nodes it needs.
pub struct Shopping {
    pub ui: Ui,
    field: NodeId,
    add: NodeId,
    list: NodeId,
    status: NodeId,
    /// The rows, in order.
    pub rows: Vec<NodeId>,
}

impl Shopping {
    pub fn new() -> Shopping {
        let mut ui = Ui::new();
        ui.set_stylesheet("app", STYLE).expect("css");

        // ui.add(parent, type, inline CSS) makes a node; classes and properties follow
        let root = ui.add(None, "box", "").unwrap();
        ui.add_class(root, "app").unwrap();
        let title = ui.add_text(root, "Shopping list", "").unwrap();
        ui.add_class(title, "title").unwrap();

        let form = ui.add(Some(root), "box", "").unwrap();
        ui.add_class(form, "form").unwrap();
        let field = ui.add(Some(form), "input", "").unwrap();
        ui.add_class(field, "field").unwrap();
        ui.set(field, "placeholder", "Something to buy").unwrap();
        ui.set(field, "on-submit", "item.add").unwrap(); // Enter in the field
        let add = ui.add_text(form, "Add", "").unwrap();
        ui.add_class(add, "btn").unwrap();
        ui.set(add, "on-click", "item.add").unwrap(); // an action name, as in markup

        let list = ui.add(Some(root), "box", "flex-direction: column; gap: 4").unwrap();
        // a property bound to a signal, as `text={status}` in markup
        let status = ui.add_text(root, "", "").unwrap();
        ui.add_class(status, "status").unwrap();
        ui.bind(status, "text", "status").unwrap();
        ui.set_data("status", "Nothing yet");

        ui.set_root(root).unwrap();
        Shopping { ui, field, add, list, status, rows: Vec::new() }
    }
    // endregion

    // region: actions
    /// What the actions do. Input goes in, actions come out.
    pub fn action(&mut self, a: &Action) {
        match &*a.name {
            "item.add" => {
                let text = self.ui.get(self.field, "text").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
                if text.trim().is_empty() {
                    return;
                }
                let row = self.ui.add_text(self.list, &text, "").unwrap();
                self.ui.add_class(row, "row").unwrap();
                self.ui.set(row, "on-click", "item.remove").unwrap();
                self.ui.set(self.field, "text", "").unwrap();
                self.rows.push(row);
            }
            // the action's node is the row that was clicked
            "item.remove" => {
                self.rows.retain(|&r| r != a.node);
                self.ui.destroy(a.node).unwrap();
            }
            _ => return,
        }
        self.ui.set_data("status", format!("Items: {}", self.rows.len()));
    }
    // endregion

    /// The text of each row.
    pub fn items(&self) -> Vec<String> {
        self.rows.iter().filter_map(|&r| self.ui.get(r, "text").ok()?.as_str().map(str::to_string)).collect()
    }

    /// A user types into the field and presses the button.
    fn type_and_add(&mut self, text: &str) {
        self.ui.set(self.field, "text", text).unwrap();
        self.click(self.add);
    }

    fn click(&mut self, node: NodeId) {
        self.ui.update(360.0, 240.0);
        let r = self.ui.layout(node).unwrap().rect;
        let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
        let mut actions = self.ui.input(Input::PointerMove { x, y });
        actions.extend(self.ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() }));
        actions.extend(self.ui.input(Input::PointerUp { x, y, button: PointerButton::Primary }));
        for a in actions {
            self.action(&a);
        }
    }
}

impl Default for Shopping {
    fn default() -> Self {
        Shopping::new()
    }
}
