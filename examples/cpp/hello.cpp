// renderfi from C++ through the generated header-only wrapper.
//   scripts/build_cpp_example.sh
#include <renderfi/renderfi.hpp>
#include <cstdio>

int main() {
    rf::Context ui;  // created here, destroyed at the end of main
    RfNode root = ui.loadMarkup(R"(
        <box style="flex-direction: column; padding: 24; gap: 10; background-color: #1d1f23; color: #d8dbe0">
          <style> .title { font-size: 26 } .cpp { color: #6fa8dc } </style>
          <text class="title">Hello from <b class="cpp">C++</b></text>
          <text text={greeting}/>
          <input placeholder="type here" style="width: 240; height: 24; padding: 0 6; background-color: #111317"/>
        </box>)");
    ui.setRoot(root);
    RfValue v = rf::value(std::string_view("Methods, string_view and exceptions come from the spec."));
    ui.setData("greeting", &v);

    for (RfTypeId t : ui.enumerateTypes()) {  // the two-call idiom became a std::vector
        std::string_view name = ui.getAtomName(ui.getTypeInfo(t).name);  // the out parameter became the return value
        std::printf("type %.*s\n", (int)name.size(), name.data());
    }
    try {
        ui.loadMarkup("<box><nope/></box>");
    } catch (const rf::Error& e) {
        std::printf("caught: %s\n", e.what());
    }
    ui.update(560, 180);
    std::string_view tree = ui.dumpAccessibility();
    std::printf("%.*s", (int)tree.size(), tree.data());
    const char* out = "out/hello_cpp.png";
    RfRenderToPngInfo png{RF_STRUCTURE_TYPE_RENDER_TO_PNG_INFO, nullptr, out, std::char_traits<char>::length(out), 560, 180, 1.0f};
    ui.renderToPng(&png);
    std::printf("wrote %s\n", out);
}
