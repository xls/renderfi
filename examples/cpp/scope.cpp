// A native widget in C++: an oscilloscope. One class with virtual methods
// (rf::NativeWidget from the generated wrapper) measures, paints, handles
// the mouse and describes itself to screen readers.
//   scripts/build_cpp_example.sh
#include <renderfi/renderfi.hpp>
#include <cmath>
#include <cstdio>
#include <string>
#include <vector>

// region: class
// <scope frequency="3" gain="0.8"/>
class Scope : public rf::NativeWidget {
public:
    explicit Scope(rf::Widget w) { read(w); }

    bool measure(rf::Widget, float availableWidth, float, float& width, float& height) override {
        // as wide as offered (320 when there is no limit), 2:1
        width = std::isfinite(availableWidth) && availableWidth > 0 ? availableWidth : 320.0f;
        height = width * 0.5f;
        return true;
    }
    // endregion

    void paint(rf::Widget w, rf::Painter p) override {
        RfWidgetState s = w.getState();
        RfRect all{0, 0, s.width, s.height};
        p.gradient(&all, 6, 0xFF0C1410, 0xFF050A08);
        // the grid: 8 x 4 divisions, one device pixel wide
        float thin = 1.0f / s.pixelScale;
        for (int i = 1; i < 8; i++) {
            RfRect line{std::round(s.width * i / 8), 0, thin, s.height};
            p.rect(&line, 0, i == 4 ? 0xFF2E5A40 : 0xFF1A3526);
        }
        for (int i = 1; i < 4; i++) {
            RfRect line{0, std::round(s.height * i / 4), s.width, thin};
            p.rect(&line, 0, i == 2 ? 0xFF2E5A40 : 0xFF1A3526);
        }
        // the trace: one path, a glow under a sharp line
        std::vector<RfDrawCommand> path;
        for (int i = 0; i <= 240; i++) {
            float t = i / 240.0f;
            float v = gain_ * (std::sin(t * 6.2831853f * frequency_) * 0.8f + std::sin(t * 6.2831853f * frequency_ * 3.1f) * 0.2f);
            RfDrawCommand c{};
            c.verb = i == 0 ? RF_DRAW_VERB_MOVE_TO : RF_DRAW_VERB_LINE_TO;
            c.v[0] = t * s.width;
            c.v[1] = s.height * 0.5f - v * s.height * 0.45f;
            path.push_back(c);
        }
        RfDrawCommand glow{};
        glow.verb = RF_DRAW_VERB_STROKE;
        glow.color = 0x4040FF90;
        glow.v[0] = 5;
        path.push_back(glow);
        RfDrawCommand line = glow;
        line.color = 0xFF7DFFB0;
        line.v[0] = 1.5f;
        path.push_back(line);
        p.path(path.data(), path.size());
        // the cursor line follows the pointer
        if (cursor_ >= 0) {
            RfRect mark{std::round(cursor_), 0, thin, s.height};
            p.rect(&mark, 0, 0xFFFFD060);
        }
        // the readout, in the node's CSS font
        RfTextStyle text = rf::init<RfTextStyle>();
        text.color = 0xFF7DFFB0;
        text.fontSize = s.fontSize;
        text.monospace = 1;
        char label[64];
        std::snprintf(label, sizeof label, "%.1f Hz  gain %.2f", frequency_, gain_);
        p.text(label, &text, 8, 6);
        RfRect frame{0, 0, s.width, s.height};
        p.border(&frame, 6, 1, s.focused ? 0xFF7DFFB0 : 0xFF2E5A40);
    }

    // region: event
    bool event(rf::Widget w, const RfWidgetEvent& e) override {
        switch (e.type) {
        case RF_WIDGET_EVENT_POINTER_MOVE:
            cursor_ = e.x;
            w.requestRepaint();
            return false;
        case RF_WIDGET_EVENT_POINTER_LEAVE:
            cursor_ = -1;
            w.requestRepaint();
            return false;
        case RF_WIDGET_EVENT_WHEEL: {
            // the wheel changes the frequency: the property follows, the app hears about it
            frequency_ = std::fmax(0.5f, frequency_ - e.dy * 0.01f);
            RfValue v = rf::value(static_cast<double>(frequency_));
            w.setProperty(frequency_atom_, &v);
            std::string text = std::to_string(frequency_);
            RfValue payload = rf::value(std::string_view(text));
            w.emit("scope.frequency", &payload);
            w.requestRepaint();
            return true;
        }
        default:
            return false;
        }
    }
    // endregion

    void propsChanged(rf::Widget w, const RfAtom*, uint32_t) override { read(w); }

    void access(rf::Widget w, rf::AccessBuilder b) override {
        RfWidgetState s = w.getState();
        RfRect all{0, 0, s.width, s.height};
        b.begin(1, "meter", "Trace", &all);
        b.setValue(std::to_string(frequency_) + " Hz");
        b.end();
    }

private:
    void read(rf::Widget w) {
        // atoms name properties; rfIntern may be called from a callback
        RfContext ctx = w.getState().context;
        frequency_atom_ = rfIntern(ctx, "frequency", 9);
        frequency_ = static_cast<float>(w.getProperty(frequency_atom_).number[0]);
        gain_ = static_cast<float>(w.getProperty(rfIntern(ctx, "gain", 4)).number[0]);
    }

    float frequency_ = 1, gain_ = 1, cursor_ = -1;
    RfAtom frequency_atom_ = 0;
};

static RfPropertyDesc number_property(const char* name, double value) {
    RfPropertyDesc p = rf::init<RfPropertyDesc>();
    p.name = name;
    p.nameLength = std::char_traits<char>::length(name);
    p.valueType = RF_VALUE_TYPE_FLOAT;
    p.flags = RF_PROPERTY_PAINT_BIT;
    p.defaultValue = rf::value(value);
    return p;
}

int main() {
    // region: register
    rf::Context ui;
    rf::registerNativeWidget<Scope>(ui, "scope", "box", {number_property("frequency", 2.0), number_property("gain", 1.0)});

    RfNode root = ui.loadMarkup(R"(
        <box style="flex-direction: column; padding: 20; gap: 12; background-color: #101214; color: #c8ccd2">
          <text style="font-size: 18">Oscilloscope: a native widget in C++</text>
          <box style="flex-direction: row; gap: 12">
            <scope id="a" frequency="3" gain="0.9" style="flex-grow: 1; flex-basis: 0; font-size: 12"/>
            <scope id="b" frequency="7.5" gain="0.5" style="flex-grow: 1; flex-basis: 0; font-size: 12"/>
          </box>
          <text style="color: #7c838e">The wheel over a scope changes its frequency.</text>
        </box>)");
    ui.setRoot(root);
    ui.update(720, 300);
    // endregion

    // the pointer over the first scope, then the wheel: an event and an action
    RfInputEvent e = rf::init<RfInputEvent>();
    e.type = RF_INPUT_POINTER_MOVE;
    e.x = 150;
    e.y = 120;
    ui.input(&e);
    e.type = RF_INPUT_WHEEL;
    e.dy = -120;
    ui.input(&e);
    RfAction a{};
    while (rfNextAction(ui.handle(), &a) == RF_SUCCESS) {
        if (a.event == RF_ACTION_EMIT)
            std::printf("action %.*s = %.*s\n", (int)a.nameLength, a.name, (int)a.payload.stringLength, a.payload.string);
    }

    std::string_view tree = ui.dumpAccessibility();
    std::printf("%.*s", (int)tree.size(), tree.data());
    const char* out = "out/scope_cpp.png";
    RfRenderToPngInfo png{RF_STRUCTURE_TYPE_RENDER_TO_PNG_INFO, nullptr, out, std::char_traits<char>::length(out), 720, 300, 1.0f};
    ui.renderToPng(&png);
    std::printf("wrote %s\n", out);
}
