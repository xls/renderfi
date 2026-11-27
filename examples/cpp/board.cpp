// Two more native widgets in C++:
// - <masonry>: places its child nodes itself (a layout callback);
// - <note>: a small text view with a selection and a caret, made with a
//   text layout handle, that tells the input method where its caret is.
//   scripts/build_cpp_example.sh
#include <renderfi/renderfi.hpp>
#include <algorithm>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <string>
#include <vector>

static void expect(bool ok, const char* what) {
    if (!ok) {
        std::fprintf(stderr, "board.cpp: %s\n", what);
        std::exit(1);
    }
}

// region: layout
// <masonry> puts every child under the shorter of two columns.
class Masonry : public rf::NativeWidget {
public:
    explicit Masonry(rf::Widget) {}

    // The height comes from the children: measure may ask them.
    bool measure(rf::Widget w, float availableWidth, float, float& width, float& height) override {
        width = std::isfinite(availableWidth) ? availableWidth : 400.0f;
        height = flow(w, width, nullptr);
        return true;
    }

    // Overriding layout() makes the widget place its children.
    void layout(rf::Widget w, float width, float, rf::Children children) override { flow(w, width, &children); }

    void paint(rf::Widget, rf::Painter) override {}

private:
    static constexpr float gap = 8;

    float flow(rf::Widget w, float width, rf::Children* place) {
        float column = (width - gap) / 2, heights[2] = {0, 0};
        std::vector<RfNode> nodes = w.getChildren();
        for (uint32_t i = 0; i < nodes.size(); i++) {
            // the size the child wants in a column: its CSS size, else its content
            RfSize size = w.measureChild(nodes[i], column, INFINITY);
            int c = heights[1] < heights[0];
            RfRect r{c * (column + gap), heights[c], column, size.height};
            if (place) place->place(i, &r); // local coordinates
            heights[c] += size.height + gap;
        }
        return std::max(heights[0], heights[1]) - gap;
    }
};
// endregion

// region: text
// <note text="..."/>: wrapped text with a selection and a caret.
class Note : public rf::NativeWidget {
public:
    explicit Note(rf::Widget w) {
        // a property's string is valid during the callback only: copy it
        RfValue v = w.getProperty(rfIntern(w.getState().context, "text", 4));
        text_.assign(v.string, v.stringLength);
    }

    void paint(rf::Widget w, rf::Painter p) override {
        RfWidgetState s = w.getState();
        // a text layout lives until this callback returns: make it where it is used
        rf::TextLayout t = w.layoutText(text(), nullptr, s.width);
        for (const RfRect& r : t.getSelectionRects(start_, end_)) p.rect(&r, 2, 0x664A8CFF);
        p.textLayout(t, 0, 0, s.color);
        if (s.focused) {
            RfRect caret = t.getCaret(end_);
            caret.width = 1.5f;
            p.rect(&caret, 0, s.color);
        }
        lines_ = t.getMetrics().lineCount;
    }

    bool event(rf::Widget w, const RfWidgetEvent& e) override {
        bool down = e.type == RF_WIDGET_EVENT_POINTER_DOWN;
        if (down || (e.type == RF_WIDGET_EVENT_POINTER_MOVE && (e.buttons & 1))) {
            rf::TextLayout t = w.layoutText(text(), nullptr, w.getState().width);
            end_ = t.hitTest(e.x, e.y); // a point to a byte offset
            if (down) start_ = end_;
            // the input method opens its window at the caret
            RfRect caret = t.getCaret(end_);
            caret.width = 2;
            w.setImeArea(&caret);
            w.requestRepaint();
            return true;
        }
        return false;
    }
    // endregion

    size_t start_ = 0, end_ = 0;
    uint32_t lines_ = 0;

private:
    std::string_view text() const { return text_; }
    std::string text_;
};

static Note* the_note = nullptr;

// A Note that tells the example where it is.
class TestNote : public Note {
public:
    explicit TestNote(rf::Widget w) : Note(w) { the_note = this; }
};

int main() {
    rf::Context ui;
    rf::registerNativeWidget<Masonry>(ui, "masonry");
    RfPropertyDesc text = rf::init<RfPropertyDesc>();
    text.name = "text";
    text.nameLength = 4;
    text.valueType = RF_VALUE_TYPE_STRING;
    text.flags = RF_PROPERTY_PAINT_BIT;
    text.defaultValue = rf::value(std::string_view(""));
    RfValue yes = rf::value(std::string_view("true"));
    RfField focusable{"focusable", 9, yes};
    rf::registerNativeWidget<TestNote>(ui, "note", "box", {text}, {focusable});

    RfNode root = ui.loadMarkup(R"(
        <box style="flex-direction: column; padding: 16; gap: 10; background-color: #101214; color: #c8ccd2">
          <style> .card { background-color: #1c2026; border-radius: 6; padding: 10 } </style>
          <text style="font-size: 18">A masonry layout and a text view: native widgets in C++</text>
          <masonry id="m">
            <box class="card" style="height: 70"><text>One</text></box>
            <box class="card"><note text="Drag over this text to select it. The lines wrap at the width of the card."
                 style="height: 90; flex-grow: 1"/></box>
            <box class="card" style="height: 40"><text>Three</text></box>
            <box class="card"><text>Four: as high as its text, which wraps in the column the widget gave it.</text></box>
          </masonry>
        </box>)");
    ui.setRoot(root);
    ui.update(520, 300);

    // drag over the note: a selection, and a caret area for the input method
    RfInputEvent e = rf::init<RfInputEvent>();
    auto send = [&](RfInputType type, float x, float y) {
        e.type = type;
        e.x = x;
        e.y = y;
        ui.input(&e);
    };
    send(RF_INPUT_POINTER_MOVE, 320, 70);
    send(RF_INPUT_POINTER_DOWN, 320, 70);
    send(RF_INPUT_POINTER_MOVE, 420, 92);
    send(RF_INPUT_POINTER_UP, 420, 92);
    expect(the_note && the_note->end_ > the_note->start_ && the_note->start_ > 0, "the drag selects text");
    RfRect ime = ui.getImeArea();
    expect(ime.x > 270 && ime.y > 70 && ime.height > 10, "the caret area is in window coordinates");

    const char* out = "out/board_cpp.png";
    RfRenderToPngInfo png{RF_STRUCTURE_TYPE_RENDER_TO_PNG_INFO, nullptr, out, std::char_traits<char>::length(out), 520, 300, 1.0f};
    ui.renderToPng(&png);
    expect(the_note->lines_ >= 2, "the note wraps");
    std::string_view tree = ui.dumpTree();
    expect(tree.find("masonry #m [16 ") != std::string_view::npos, "the masonry is in the tree");
    std::printf("selection %zu..%zu, %u lines, caret area at %.0f,%.0f\nwrote %s\n", the_note->start_, the_note->end_, the_note->lines_, ime.x, ime.y, out);
}
