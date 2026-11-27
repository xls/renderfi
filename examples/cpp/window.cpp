// A windowed renderfi app in C++: rf::App, a window, widgets, and run()
// with a lambda. Build: scripts/build_cpp_example.sh (it runs this example
// headless); then ./out/window_cpp opens the window.
// RF_AUTOCLOSE_MS=2000 closes it after two seconds.
#include <renderfi/renderfi.hpp>
#include <cstdio>
#include <string>

// region: cpp-window
static const char* MARKUP = R"(
<box style='flex-direction: column; gap: 12; padding: 20; background-color: #1d1f23; color: #d8dbe0'>
  <text style='font-size: 20'>Hello from C++</text>
  <button on-click='add' style='align-self: flex-start; padding: 6 14'><text>Add one</text></button>
  <text id='count'>Clicked 0 times</text>
  <slider id='volume' max='100' value='25' on-change='volume' style='width: 240'/>
  <text id='level'>Volume 25</text>
</box>)";

int main() {
    try {
        rf::App app("Hello", "org.renderfi.hello");
        rf::Context ui;
        ui.enableWidgets();  // <button>, <slider>, <select>, <tree-view>, ...
        ui.setRoot(ui.loadMarkup(MARKUP));
        rf::Window window = app.window(ui, "renderfi from C++", 480, 320);
        std::printf("window open, drawn by the %s\n", window.getState().gpu ? "GPU" : "CPU");

        auto set_text = [&](const char* id, const std::string& text) {
            RfValue v = rf::value(text);
            ui.setProperty(ui.getNodeById(id), ui.atom("text"), &v);
        };
        int clicks = 0;
        app.run([&] {  // once per turn of the loop; it sleeps while nothing changes
            RfAction a{};
            a.sType = RF_STRUCTURE_TYPE_ACTION;
            while (rfNextAction(ui.handle(), &a) == RF_SUCCESS) {
                std::string_view name(a.name, a.nameLength);
                if (name == "add") {
                    set_text("count", "Clicked " + std::to_string(++clicks) + " times");
                } else if (name == "volume") {
                    RfValue v = ui.getProperty(a.node, ui.atom("value"));
                    set_text("level", "Volume " + std::to_string(static_cast<int>(v.number[0])));
                }
            }
            return true;  // false ends run()
        });
    } catch (const rf::Error& e) {
        std::fprintf(stderr, "%s\n", e.what());
        return 1;
    }
    return 0;
}
// endregion
