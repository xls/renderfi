// renderfi from C++ through the generated header-only wrapper.
//   scripts/build_cpp_example.sh
#include <renderfi/renderfi.hpp>
#include <cstdio>

int main() {
    rf::Context ui;  // created here, destroyed at the end of main
    rf::Node root = ui.loadMarkup(R"(
        <box style="flex-direction: column; padding: 24; gap: 10; background-color: #1d1f23; color: #d8dbe0">
          <style> .title { font-size: 26 } .cpp { color: #6fa8dc } </style>
          <text class="title">Hello from <b class="cpp">C++</b></text>
          <text text={greeting}/>
          <input placeholder="type here" style="width: 240; height: 24; padding: 0 6; background-color: #111317"/>
        </box>)");
    ui.setRoot(root);
    rf::setSignal(ui, "greeting", "Methods, string_view and exceptions come from the spec.");

    // the engine's parts are objects: ui.engine.types, ui.engine.plugins, ui.tools...
    for (RfTypeId t : ui.engine.types.enumerate()) {  // the two-call idiom became a std::vector
        std::string_view name = ui.engine.types.getAtomName(ui.engine.types.getInfo(t).name);  // the out parameter became the return value
        std::printf("type %.*s\n", (int)name.size(), name.data());
    }
    try {
        ui.loadMarkup("<box><nope/></box>");
    } catch (const rf::Error& e) {
        std::printf("caught: %s\n", e.what());
    }
    ui.update(560, 180);
    std::string_view tree = ui.tools.dumpAccessibility();
    std::printf("%.*s", (int)tree.size(), tree.data());
    // a C++ struct for RfRenderToImageInfo: sType is set, the rest is zero,
    // the path is a std::string_view; the format comes from the extension
    const char* out = "out/hello_cpp.png";
    ui.renderToImage({.path = out, .width = 560, .height = 180});
    std::printf("wrote %s\n", out);
    // the same picture as JPEG bytes in memory
    rf::Bytes jpeg = ui.renderToImage({.format = RF_IMAGE_FORMAT_JPEG, .quality = 85, .width = 560, .height = 180});
    std::printf("a JPEG of %zu bytes\n", jpeg.size);
}
