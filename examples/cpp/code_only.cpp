// A UI made in C++ code, with no markup: docs/guide/howto-ui-without-markup.md.
// A small form, a list and a button; every node is made with createNode.
//   scripts/build_cpp_example.sh
#include <renderfi/renderfi.hpp>
#include <algorithm>
#include <cstdio>
#include <string>
#include <vector>

// region: style
// The look: a stylesheet as a string. Inline styles (`.style` of
// rf::NodeCreateInfo, node.setStyle) work too, and win over it.
static const char* STYLE = R"(
    .app { flex-direction: column; gap: 8; padding: 16; background-color: #1d1f23; color: #d8dbe0 }
    .title { font-size: 18; font-weight: bold }
    .form { flex-direction: row; gap: 8 }
    .field { width: 200; height: 26; padding: 0 6; border-radius: 4; background-color: #111317 }
    .btn { padding: 4 12; border-radius: 4; background-color: #3c74d6; cursor: pointer }
    .btn:hover { background-color: #4a84e6 }
    .list { flex-direction: column; gap: 4 }
    .row { padding: 4 8; border-radius: 4; background-color: #2a2d34; cursor: pointer }
    .status { color: #8a909a }
)";
// endregion

// region: build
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
    // endregion

    // region: actions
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
    // endregion

    // A user clicks a node: pointer events in, the actions it caused out.
    void click(rf::Node node) {
        ui.update(360, 240);  // input needs a layout
        RfRect r = node.layout();
        float x = r.x + r.width / 2, y = r.y + r.height / 2;
        ui.input({.type = RF_INPUT_POINTER_MOVE, .x = x, .y = y});
        ui.input({.type = RF_INPUT_POINTER_DOWN, .x = x, .y = y, .button = RF_POINTER_BUTTON_PRIMARY});
        ui.input({.type = RF_INPUT_POINTER_UP, .x = x, .y = y});
        std::vector<RfAction> actions;
        while (std::optional<RfAction> a = ui.nextAction()) actions.push_back(*a);
        for (const RfAction& a : actions) action(a);
    }
};

int main() {
    Shopping app;
    for (const char* item : {"Milk", "Bread"}) {
        app.field.set("text", rf::value(std::string_view(item)));  // as if the user typed it
        app.click(app.add);
    }
    app.ui.update(360, 240);  // bindings follow their signals at the update
    if (app.rows.size() != 2 || app.status.text() != "Items: 2") {
        std::fprintf(stderr, "expected two rows\n");
        return 1;
    }
    app.click(app.rows[0]);  // a click on a row removes it
    if (app.rows.size() != 1 || app.rows[0].text() != "Bread") {
        std::fprintf(stderr, "expected Bread to stay\n");
        return 1;
    }
    app.ui.update(360, 240);
    std::string_view tree = app.ui.tools.dumpAccessibility();
    std::printf("%.*s", (int)tree.size(), tree.data());
    app.ui.renderToImage({.path = "out/code_only_cpp.png", .width = 360, .height = 240});
    std::printf("wrote out/code_only_cpp.png\n");
}
