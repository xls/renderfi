// The C++ code of docs/guide/c-and-bindings.md. Build and run: scripts/check_guide.sh
#include <renderfi/renderfi.hpp>
#include <cstdio>
#include <cstring>
#include <thread>

// region: cpp-setup
// rf::Context owns the RfContext. Methods are the C functions without the "rf"
// prefix and the context argument. A negative RfResult throws rf::Error.
static const char* MARKUP =
    "<box style='flex-direction: column; gap: 8; padding: 16; background-color: #1d1f23; color: #d8dbe0'>"
    "  <style> .btn { align-self: flex-start; padding: 6 14; border-radius: 4; background-color: #383b42 } </style>"
    "  <text text={title}>Title</text>"
    "  <repeat each={files} style='flex-direction: column'><text text={item.name}/></repeat>"
    "  <canvas src='plot' style='height: 60; background-color: #111317'/>"
    "</box>";

// rf::value makes an RfValue. A string value points at your bytes: keep them alive during the call.
static void setup(rf::Context& ui, RfNode& root, RfNode& button) {
    root = ui.loadMarkup(MARKUP);  // throws rf::Error with the parse problems
    ui.setRoot(root);
    ui.setStylesheet("theme", ".btn:hover { background-color: #454953 }");

    RfValue title = rf::value(std::string_view("Hello from C++"));
    ui.setData("title", &title);
    RfField f1[1] = {{"name", 4, rf::value(std::string_view("main.cpp"))}};
    RfField f2[1] = {{"name", 4, rf::value(std::string_view("renderfi.hpp"))}};
    RfRow rows[2] = {{"a", 1, f1, 1}, {"b", 1, f2, 1}};
    ui.setList("files", rows, 2);

    // markup gives no handles to its nodes: keep the handles of nodes you make yourself
    auto set = [&](RfNode node, const char* prop, std::string_view text) {
        RfValue v = rf::value(text);
        ui.setProperty(node, ui.atom(prop), &v);
    };
    // one call makes a node with its parent, classes and text (RfNodeCreateInfo has more: id, CSS, properties)
    auto make = [&](RfNode parent, std::string_view type, const char* classes, const char* text) {
        RfNodeCreateInfo ci{};
        ci.sType = RF_STRUCTURE_TYPE_NODE_CREATE_INFO;
        ci.typeName = type.data();
        ci.typeNameLength = type.size();
        ci.parent = parent;
        ci.classes = classes;
        ci.classesLength = classes ? std::strlen(classes) : 0;
        ci.text = text;
        ci.textLength = text ? std::strlen(text) : 0;
        return ui.createNode(&ci);
    };
    button = make(root, "box", "btn", nullptr);
    set(button, "on-click", "go");
    make(button, "text", nullptr, "Go");
}
// endregion

// region: cpp-input
// Click a node like a user, then read the actions it caused.
static int click(rf::Context& ui, RfNode node, std::string_view expect) {
    ui.update(480, 300);  // input needs a layout
    RfRect r = ui.getLayout(node);  // out parameters became return values
    RfInputEvent e = rf::init<RfInputEvent>();
    e.x = r.x + r.width / 2;
    e.y = r.y + r.height / 2;
    e.type = RF_INPUT_POINTER_MOVE; ui.input(&e);
    e.type = RF_INPUT_POINTER_DOWN; e.button = 0; ui.input(&e);
    e.type = RF_INPUT_POINTER_UP; ui.input(&e);

    int found = 0;
    for (;;) {
        RfAction a = ui.nextAction();
        if (!a.name) break;  // the queue is empty (RF_EMPTY leaves the struct as it was)
        std::string_view name(a.name, a.nameLength);  // valid until the next input or update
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
    ui.setDrawing("plot", cmds, 3);
    uint32_t pixels[4] = {0xFFFF0000, 0xFF00FF00, 0xFF0000FF, 0xFFFFFFFF};
    ui.setImage("dots", 2, 2, pixels, 4);
}
// endregion

// region: cpp-tree
// Read the tree back. Lists come back as std::vector, text as std::string_view
// (valid until the next text call), and "not there" as node 0.
static size_t read_tree(rf::Context& ui) {
    ui.update(480, 300);  // boxes and computed values come from the last update
    std::vector<RfNode> rows = ui.querySelectorAll(0, "repeat > text");  // 0: the whole tree
    for (RfNode row : rows) {
        std::string_view text = ui.getText(row);
        RfNodeBox box = ui.getNodeBox(row);
        std::printf("%.*s at %.0f,%.0f\n", (int)text.size(), text.data(), box.borderBox.x, box.borderBox.y);
    }
    RfNode list = ui.getParent(rows.at(0));
    std::printf("the list has %u children\n", ui.getChildCount(list));
    return rows.size();
}
// endregion

// region: cpp-thread
// Another thread may call the functions marked `any` in the spec. Its changes are
// queued, and applied together at the next update() on the owner thread.
static void add_from_thread(rf::Context& ui, RfNode parent) {
    std::thread([&ui, parent] {
        RfNodeCreateInfo ci{};
        ci.sType = RF_STRUCTURE_TYPE_NODE_CREATE_INFO;
        ci.typeName = "text";
        ci.typeNameLength = 4;
        ci.parent = parent;
        ci.text = "added from a worker thread";
        ci.textLength = std::strlen(ci.text);
        ui.createNode(&ci);  // the handle is valid at once; the node is queued (RF_QUEUED)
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
        RfNode root, button;
        setup(ui, root, button);
        draw(ui);
        if (click(ui, button, "go") != 1) { std::fprintf(stderr, "the click made no action\n"); return 1; }
        if (read_tree(ui) != 2) { std::fprintf(stderr, "expected 2 rows\n"); return 1; }
        add_from_thread(ui, root);
        const char* out = "out/guide_cpp.png";
        RfRenderToPngInfo png{RF_STRUCTURE_TYPE_RENDER_TO_PNG_INFO, nullptr, out, std::strlen(out), 480, 300, 1.0f};
        ui.renderToPng(&png);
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
