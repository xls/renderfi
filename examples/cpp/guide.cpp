// The C++ code of docs/guide/c-and-bindings.md. Build and run: scripts/check_guide.sh
#include <renderfi/renderfi.hpp>
#include <cstdio>
#include <cstring>
#include <thread>

// region: cpp-setup
// rf::Context owns the RfContext. Its methods are the C functions of the group
// `ui` without "rf" and the context argument; its parts are members (ui.styles,
// ui.data, ui.engine.plugins). A node is an rf::Node with methods of its own.
// A negative RfResult throws rf::Error.
static const char* MARKUP =
    "<box style='flex-direction: column; gap: 8; padding: 16; background-color: #1d1f23; color: #d8dbe0'>"
    "  <style> .btn { align-self: flex-start; padding: 6 14; border-radius: 4; background-color: #383b42 } </style>"
    "  <text id='title'>{title} ({len(files)} files)</text>"
    "  <repeat each={files} style='flex-direction: column'><text text={item.name}/></repeat>"
    "  <canvas src='plot' style='height: 60; background-color: #111317'/>"
    "</box>";

// rf::value makes an RfValue. A string value points at your bytes: keep them alive during the call.
static void setup(rf::Context& ui, rf::Node& root, rf::Node& button) {
    root = ui.loadMarkup(MARKUP);  // throws rf::Error with the parse problems
    ui.setRoot(root);
    ui.styles.set("theme", ".btn:hover { background-color: #454953 }");

    // the state is in signals: the markup reads them in braces
    rf::setSignal(ui, "title", "Hello from C++");
    RfField f1[1] = {{"name", 4, rf::value(std::string_view("main.cpp"))}};
    RfField f2[1] = {{"name", 4, rf::value(std::string_view("renderfi.hpp"))}};
    RfRow rows[2] = {{"a", 1, f1, 1}, {"b", 1, f2, 1}};
    RfSignalWrite list = rf::init<RfSignalWrite>();  // sType is set
    list.op = RF_SIGNAL_OP_SET_LIST;
    list.path = "files";
    list.pathLength = 5;
    list.pRows = rows;
    list.rowCount = 2;
    ui.data.write(&list, 1);

    // markup gives no handles to its nodes: keep the handles of nodes you make yourself
    auto set = [&](rf::Node node, const char* prop, std::string_view text) {
        node.set(prop, rf::value(text));  // the property by its name, or by its atom
    };
    // one call makes a node with its parent, classes and text (RfNodeCreateInfo has more: id, CSS, properties)
    // (rf::NodeCreateInfo: sType is set, the strings are std::string_view, an empty one is none)
    auto make = [&](rf::Node parent, std::string_view type, std::string_view classes, std::string_view text) {
        return ui.createNode({.typeName = type, .parent = parent, .classes = classes, .text = text});
    };
    button = make(root, "box", "btn", {});
    set(button, "on-click", "go");
    make(button, "text", {}, "Go");
}
// endregion

// region: cpp-signals
// rf::Signal<T> is a typed handle of a signal. A value that follows from other
// values is a computed signal: an expression, with no list of dependencies.
// rf::watch runs a callable when a signal changed: for work outside the UI.
static void signals(rf::Context& ui) {
    rf::Signal<double> price{ui, "cart.price", 2.5};
    rf::Signal<int64_t> qty{ui, "cart.qty", 2};
    rf::setComputed(ui, "cart.total", "cart.price * cart.qty");

    int saves = 0;
    rf::SignalWatch watch = rf::watch(ui, "cart.total", [&](const RfSignalChange&) { saves++; });  // it ends with the object

    qty = 3;   // a write
    qty += 1;  // read, then write
    int64_t n = qty;
    rf::Signal<double> total{ui, "cart.total"};  // a computed signal reads like any other
    if (n != 4 || total.get() != 10.0) throw rf::Error(RF_ERROR_INVALID_ARGUMENT, "cart.total is not 10");
    ui.update(480, 300);  // the readers follow here, and the watch is called once
    if (saves != 1) throw rf::Error(RF_ERROR_INVALID_ARGUMENT, "the watch did not run once");
}
// endregion

// region: cpp-input
// Click a node like a user, then read the actions it caused.
static int click(rf::Context& ui, rf::Node node, std::string_view expect) {
    ui.update(480, 300);  // input needs a layout
    RfRect r = node.layout();  // out parameters became return values
    float x = r.x + r.width / 2, y = r.y + r.height / 2;
    ui.input({.type = RF_INPUT_POINTER_MOVE, .x = x, .y = y});
    ui.input({.type = RF_INPUT_POINTER_DOWN, .x = x, .y = y, .button = RF_POINTER_BUTTON_PRIMARY});
    ui.input({.type = RF_INPUT_POINTER_UP, .x = x, .y = y});

    int found = 0;
    for (;;) {
        std::optional<RfAction> a = ui.nextAction();
        if (!a) break;  // the queue is empty (RF_EMPTY: nothing to give back)
        std::string_view name(a->name, a->nameLength);  // valid until the next input or update
        std::printf("action %.*s\n", (int)name.size(), name.data());
        if (name == expect) found++;
    }
    return found;
}
// endregion

// region: cpp-draw
// A canvas takes draw commands, an image takes premultiplied 0xAARRGGBB pixels.
static void draw(rf::Context& ui) {
    RfDrawCommand cmds[3]{};
    cmds[0].verb = RF_DRAW_VERB_MOVE_TO;  cmds[0].v[1] = 50;
    cmds[1].verb = RF_DRAW_VERB_CUBIC_TO; cmds[1].v[0] = 80; cmds[1].v[1] = 50; cmds[1].v[2] = 120; cmds[1].v[3] = 5; cmds[1].v[4] = 300; cmds[1].v[5] = 10;
    cmds[2].verb = RF_DRAW_VERB_STROKE;   cmds[2].color = 0xFF4A8CFF; cmds[2].v[0] = 2;
    ui.assets.setDrawing("plot", cmds, 3);
    uint32_t pixels[4] = {0xFFFF0000, 0xFF00FF00, 0xFF0000FF, 0xFFFFFFFF};
    ui.assets.setImage("dots", 2, 2, pixels, 4);
}
// endregion

// region: cpp-tree
// Read the tree back. Lists come back as std::vector, text as std::string_view
// (valid until the next text call), and "not there" as node 0 (`if (node)` is false).
static size_t read_tree(rf::Context& ui) {
    ui.update(480, 300);  // boxes and computed values come from the last update
    std::vector<rf::Node> rows = ui.querySelectorAll("repeat > text");  // the whole tree; node.querySelectorAll: below a node
    for (rf::Node row : rows) {
        std::string_view text = row.text();
        RfNodeBox box = row.box().value();  // no value (RF_EMPTY) for a node that is not laid out
        std::printf("%.*s at %.0f,%.0f\n", (int)text.size(), text.data(), box.borderBox.x, box.borderBox.y);
    }
    rf::Node list = rows.at(0).parent();
    std::printf("the list has %u children\n", list.childCount());
    return rows.size();
}
// endregion

// region: cpp-thread
// Another thread may call the functions marked `any` in the spec. Its changes are
// queued, and applied together at the next update() on the owner thread.
static void add_from_thread(rf::Context& ui, rf::Node parent) {
    std::thread([&ui, parent] {
        // the handle is valid at once; the node is queued (RF_QUEUED)
        ui.createNode({.typeName = "text", .parent = parent, .text = "added from a worker thread"});
    }).join();
}
// endregion

// region: cpp-trace
// Profiling: rf::trace::Zone times the rest of a scope, counter() records a
// number, frameMark() ends a frame. Keep the name ids (static). While tracing
// is off each call costs one branch.
static void traced_frames(rf::Context& ui, std::string_view path) {
    static const uint32_t frame_work = rf::trace::name("app.frame");
    static const uint32_t items = rf::trace::name("app.items");
    rf::trace::setEnabled(1);
    for (int i = 0; i < 3; i++) {
        {
            rf::trace::Zone zone(frame_work);
            rf::trace::counter(items, 10.0 * i);
            ui.update(480, 300);  // the engine's own zones nest inside
        }
        rf::trace::frameMark();
    }
    rf::trace::save(path);  // .json: Chrome trace events for ui.perfetto.dev
    rf::trace::setEnabled(0);
}
// endregion

int main() {
    try {
        rf::Context ui(1);
        rf::Node root, button;
        setup(ui, root, button);
        draw(ui);
        signals(ui);
        if (click(ui, button, "go") != 1) { std::fprintf(stderr, "the click made no action\n"); return 1; }
        if (read_tree(ui) != 2) { std::fprintf(stderr, "expected 2 rows\n"); return 1; }
        add_from_thread(ui, root);
        const char* out = "out/guide_cpp.png";
        ui.renderToImage({.path = out, .width = 480, .height = 300});
        std::printf("wrote %s\n", out);
        traced_frames(ui, "out/guide_cpp_trace.json");
        std::printf("wrote out/guide_cpp_trace.json\n");
        try {
            ui.loadMarkup("<box><nope/></box>");
        } catch (const rf::Error& e) {
            std::printf("caught: %s\n", e.what());
        }
    } catch (const rf::Error& e) {
        std::fprintf(stderr, "error: %s\n", e.what());
        return 1;
    }
}
