# How to build a UI in code, without markup

**Goal**: make every node in code: create nodes, set classes, properties and styles, add a stylesheet as a string, bind a property to a signal, and handle actions. Markup is optional: it makes the same tree.

The example is a small shopping list: a field, a button, a list of rows and a status line. A click on a row removes it.

| language | file | run it |
|---|---|---|
| Rust | `crates/renderfi/examples/guide_code_only.rs` | `cargo run --release -p renderfi --example guide_code_only` |
| C++ | `examples/cpp/code_only.cpp` | `scripts/build_cpp_example.sh` |
| Python | the region `py-setup` of `examples/python/guide.py` | `python3 examples/python/guide.py` |

## Steps in Rust

### 1. The look: a stylesheet string

```rust
// from: crates/renderfi/examples/guide_code_only.rs#style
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
```

### 2. Make the nodes

`ui.add(parent, type, inline CSS)` makes a node and appends it. `ui.add_text` makes a text node. Then set classes (`add_class`), properties (`set`: `placeholder`, `on-click`) and styles (`set_style`). Action names are properties, as in markup. `ui.bind(node, prop, "path")` is `prop={path}` in markup. Keep the handles of the nodes you need.

```rust
// from: crates/renderfi/examples/guide_code_only.rs#build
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
```

### 3. Handle the actions

Input goes in (`ui.input`), actions come out. The action's `node` is the node that sent it: here the row to remove.

```rust
// from: crates/renderfi/examples/guide_code_only.rs#actions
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
```

`ui.build(parent, |b| ...)` describes children with keys and changes only what differs, for lists made from data: see [markup.md](markup.md). In a window the loop is the same as for markup: see [app-loop.md](app-loop.md).

## The same in C++

`ui.createNode` makes a node with its parent, classes, inline CSS and text in one call. `node.set`, `node.setStyle` and `node.bind` follow.

```cpp
// from: examples/cpp/code_only.cpp#build
// The app owns the context and keeps the handles of the nodes it needs.
struct Shopping {
    rf::Context ui;
    rf::Node field, add, list, status;
    std::vector<rf::Node> rows;

    Shopping() {
        ui.styles.set("app", STYLE);
        // one call makes a node with its parent, classes, inline CSS and text
        auto make = [&](rf::Node parent, std::string_view type, std::string_view classes, std::string_view text = {}) {
            return ui.createNode({.typeName = type, .parent = parent, .classes = classes, .text = text});
        };
        rf::Node root = make({}, "box", "app");
        make(root, "text", "title", "Shopping list");
        rf::Node form = make(root, "box", "form");
        field = make(form, "input", "field");
        field.set("placeholder", rf::value(std::string_view("Something to buy")));
        field.set("on-submit", rf::value(std::string_view("item.add")));  // Enter in the field
        add = make(form, "text", "btn", "Add");
        add.set("on-click", rf::value(std::string_view("item.add")));  // an action name, as in markup
        list = make(root, "box", "list");
        // a property bound to a signal, as text={status} in markup
        status = make(root, "text", "status");
        status.bind("text", "status");
        rf::setSignal(ui, "status", "Nothing yet");
        ui.setRoot(root);
    }
```

```cpp
// from: examples/cpp/code_only.cpp#actions
    // What the actions do. Input goes in, actions come out.
    void action(const RfAction& a) {
        std::string_view name(a.name, a.nameLength);
        if (name == "item.add") {
            std::string text(field.text());
            if (text.empty()) return;
            rf::Node row = ui.createNode({.typeName = "text", .parent = list, .classes = "row", .text = text});
            row.set("on-click", rf::value(std::string_view("item.remove")));
            field.set("text", rf::value(std::string_view("")));
            rows.push_back(row);
        } else if (name == "item.remove") {
            // the action's node is the row that was clicked
            rf::Node row(ui.handle(), a.node);
            rows.erase(std::remove(rows.begin(), rows.end(), row), rows.end());
            row.destroy();
        } else {
            return;
        }
        std::string count = "Items: " + std::to_string(rows.size());
        rf::setSignal(ui, "status", std::string_view(count));
    }
```

In C the calls are `rfCreateNode`, `rfSetProperty`, `rfSetStyle`, `rfBindProperty` and `rfNextAction` ([c-and-bindings.md](c-and-bindings.md#c)). In Python the same calls are methods: see [c-and-bindings.md](c-and-bindings.md#python).

## Check it works

- The Rust example runs in the guide test (`cargo test --release -p renderfi --test guide`), and writes `out/guide/code_only.png`.
- The C++ example checks its rows and writes `out/code_only_cpp.png`.
- `ui.dump_tree()` and `ui.dump_accessibility()` (C++: `ui.tools.dumpTree()`) print what you made.

## Common mistakes

- **Reading a bound property before the update.** A signal reaches its readers at the next `ui.update` (or frame).
- **Styles in code for each state.** Put states in the stylesheet (`.row:hover`), and set classes from code.
- **Forgetting `set_root`.** Nothing shows until the root is set.
- **Looking for nodes by walking the tree.** Keep the handles you made, or give nodes an `id` and use `ui.find`.
- **A destroyed node in your list.** Remove its handle when you destroy it.
