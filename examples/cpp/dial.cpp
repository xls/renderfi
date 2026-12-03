// A native widget in C++ that follows CSS: the dial of templates/app
// (src/dial.rs) through the C API. docs/guide/howto-css-aware-native-widget.md.
// It reads the computed color and font size, skin variables with
// fallbacks, draws the skin's focus ring, takes keys, describes itself to
// screen readers, and passes the checklist of native widgets.
//   scripts/build_cpp_example.sh
#include <renderfi/renderfi.hpp>
#include <cmath>
#include <cstdio>
#include <cstring>
#include <string>
#include <vector>

// region: skin
// A CSS variable as a color: "#rgb", "#rrggbb" or "#rrggbbaa" (straight
// alpha 0xAARRGGBB). Variables come as text in C; a skin for a C widget
// writes its colors in hex.
static bool hex_color(std::string_view v, uint32_t& out) {
    while (!v.empty() && v.front() == ' ') v.remove_prefix(1);
    if (v.empty() || v[0] != '#') return false;
    std::string h(v.substr(1, v.find_first_of(" ;") - 1));
    if (h.size() == 3) h = {h[0], h[0], h[1], h[1], h[2], h[2]};
    if (h.size() != 6 && h.size() != 8) return false;
    uint32_t n = static_cast<uint32_t>(std::stoul(h, nullptr, 16));
    out = h.size() == 6 ? 0xFF000000u | n : (n >> 8) | (n << 24);
    return true;
}

// The first of the variables that is set and is a color, else `fallback`.
static uint32_t color_var(rf::Widget w, std::initializer_list<std::string_view> names, uint32_t fallback) {
    for (std::string_view name : names) {
        uint32_t c;
        if (hex_color(w.getVariable(name), c)) return c;
    }
    return fallback;
}
// endregion

// region: class
// <dial value="0.6" label="Volume"/>
class Dial : public rf::NativeWidget {
public:
    explicit Dial(rf::Widget w) {
        RfContext ctx = w.getState().context;
        value_atom_ = rfIntern(ctx, "value", 5);
        label_atom_ = rfIntern(ctx, "label", 5);
        value_ = static_cast<float>(w.getProperty(value_atom_).number[0]);
    }

    // The size when CSS gives none: it follows font-size.
    bool measure(rf::Widget w, float, float, float& width, float& height) override {
        width = height = std::round(w.getState().fontSize * 5);
        return true;
    }

    void paint(rf::Widget w, rf::Painter p) override {
        RfWidgetState s = w.getState();  // the computed color and font size, after :hover
        // the skin's variables, with the theme's names and fixed colors as fallbacks
        uint32_t track = color_var(w, {"--dial-track", "--rf-field"}, 0xFF2A2D34);
        uint32_t fill = color_var(w, {"--dial-fill", "--rf-accent"}, 0xFF4A8CFF);
        float width = 6, radius = std::fmin(s.width, s.height) / 2 - width / 2 - 1;
        arc(p, s, radius, 1.0f, track, width);
        if (value_ > 0) arc(p, s, radius, value_, fill, width);
        // the value in the middle, in the CSS color and size
        char label[16];
        std::snprintf(label, sizeof label, "%.0f%%", value_ * 100);
        RfTextStyle text = rf::init<RfTextStyle>();
        text.color = s.color;
        text.fontSize = s.fontSize;
        text.bold = s.bold;
        float tw = 0, th = 0;
        rfWidgetMeasureText(w, label, std::strlen(label), &text, INFINITY, &tw, &th);
        p.text(label, &text, s.width / 2 - tw / 2, s.height / 2 - th / 2);
        // the skin's focus ring, only while the focus shows (from the keyboard)
        float d = radius * 2 + width;
        RfRect ring{s.width / 2 - d / 2, s.height / 2 - d / 2, d, d};
        w.paintFocusRing(p, &ring, d / 2);
    }
    // endregion

    // region: event
    bool event(rf::Widget w, const RfWidgetEvent& e) override {
        if (e.type != RF_WIDGET_EVENT_KEY_DOWN) return false;  // Tab and the rest go on
        float to = value_;
        if (e.key == RF_KEY_RIGHT || e.key == RF_KEY_UP) to += 0.05f;
        else if (e.key == RF_KEY_LEFT || e.key == RF_KEY_DOWN) to -= 0.05f;
        else if (e.key == RF_KEY_HOME) to = 0;
        else if (e.key == RF_KEY_END) to = 1;
        else return false;
        value_ = std::fmin(1.0f, std::fmax(0.0f, to));
        // the property follows (bindings and CSS see it); the app hears about it
        w.setProperty(value_atom_, rf::value(static_cast<double>(value_)));
        RfValue payload = rf::value(static_cast<double>(value_));
        w.emit("dial.change", &payload);
        w.requestRepaint();
        return true;
    }

    void propsChanged(rf::Widget w, const RfAtom*, uint32_t) override {
        value_ = static_cast<float>(w.getProperty(value_atom_).number[0]);
    }

    // Screen readers: a slider with the node's label and the value.
    void access(rf::Widget w, rf::AccessBuilder b) override {
        RfWidgetState s = w.getState();
        RfRect all{0, 0, s.width, s.height};
        RfValue label = w.getProperty(label_atom_);
        std::string name = label.stringLength ? std::string(label.string, label.stringLength) : "Dial";
        b.begin(1, "slider", name, &all);
        b.setValue(std::to_string(static_cast<int>(std::round(value_ * 100))) + "%");
        b.end();
    }
    // endregion

private:
    // 270 degrees from the bottom left, clockwise, `to` (0 to 1) of the way.
    static void arc(rf::Painter p, const RfWidgetState& s, float radius, float to, uint32_t color, float width) {
        std::vector<RfDrawCommand> path;
        int steps = std::max(1, static_cast<int>(std::ceil(to * 48)));
        for (int i = 0; i <= steps; i++) {
            float a = (135 + 270 * to * i / steps) * 3.14159265f / 180;
            RfDrawCommand c{};
            c.verb = i == 0 ? RF_DRAW_VERB_MOVE_TO : RF_DRAW_VERB_LINE_TO;
            c.v[0] = s.width / 2 + radius * std::cos(a);
            c.v[1] = s.height / 2 + radius * std::sin(a);
            path.push_back(c);
        }
        RfDrawCommand stroke{};
        stroke.verb = RF_DRAW_VERB_STROKE;
        stroke.color = color;
        stroke.v[0] = width;
        path.push_back(stroke);
        p.path(path.data(), path.size());
    }

    float value_ = 0;
    RfAtom value_atom_ = 0, label_atom_ = 0;
};

// region: register
static void register_dial(rf::Context& ui) {
    RfPropertyDesc value = rf::PropertyDesc{.name = "value", .valueType = RF_VALUE_TYPE_FLOAT, .flags = RF_PROPERTY_PAINT_BIT,
                                            .defaultValue = rf::value(0.0)};
    RfValue yes = rf::value(std::string_view("true"));
    RfField focusable = rf::Field{.name = "focusable", .value = yes};  // Tab stops at it
    rf::registerNativeWidget<Dial>(ui, "dial", "box", {value}, {focusable});
}

// The checklist of native widgets: each check makes a new context and
// registers the types in it, as the app does.
static RfResult RF_CALL setup(void*, RfContext fresh) {
    rf::Context ui = rf::Context::borrow(fresh);  // the check owns it
    register_dial(ui);
    return RF_SUCCESS;
}
// endregion

int main() {
    rf::Context ui;
    register_dial(ui);
    // region: css
    ui.styles.set("skin", R"(
        :root { --rf-accent: #4a8cff; --rf-field: #2f333b }
        dial { padding: 4; border-radius: 50%; color: #d8dbe0; cursor: grab }
        dial:hover { color: #4a8cff }
        dial.warn { --dial-fill: #e5534b }
        dial.big { font-size: 16 }
    )");
    // endregion
    rf::Node root = ui.loadMarkup(R"(
        <box style="flex-direction: row; gap: 16; padding: 16; background-color: #17191d">
          <dial id="a" value="0.6" label="Volume"/>
          <dial id="b" class="big warn" value="0.9" label="Bass"/>
        </box>)");
    ui.setRoot(root);
    ui.update(320, 140);

    // the keyboard: the focus on the first dial, then the right arrow
    ui.getNodeById("a").focus();
    ui.input({.type = RF_INPUT_KEY_DOWN, .key = RF_KEY_RIGHT});
    while (std::optional<RfAction> a = ui.nextAction())
        if (a->event == RF_ACTION_EMIT) std::printf("action %.*s = %.2f\n", (int)a->nameLength, a->name, a->payload.number[0]);

    // the checklist: no problems
    rf::WidgetCheckInfo check{.setup = setup, .types = "dial"};
    RfWidgetCheckInfo info = check.c();
    std::vector<RfWidgetProblem> problems = ui.tools.checkNativeWidgets(&info);
    for (const RfWidgetProblem& p : problems) std::fprintf(stderr, "%.*s\n", (int)p.messageLength, p.message);
    if (!problems.empty()) return 1;

    std::string_view tree = ui.tools.dumpAccessibility();
    std::printf("%.*s", (int)tree.size(), tree.data());
    ui.renderToImage({.path = "out/dial_cpp.png", .width = 320, .height = 140});
    std::printf("wrote out/dial_cpp.png\n");
}
