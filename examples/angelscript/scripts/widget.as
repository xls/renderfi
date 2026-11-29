// A native widget written in script: a level meter that draws itself,
// takes the mouse wheel and clicks, and tells the app about changes.
//   out/angelscript/rf_as_host --window examples/angelscript/scripts/widget.as
// The class is registered under this plugin's owner. Edit the drawing while
// it runs: the host reloads the file, the type is registered again, and each
// meter keeps its level (fields of the same name and type are carried over).

int totalPaints = 0;    // read by the test
int lastValue = 0;      // the level the app last heard of
string lastError;
Painter@ kept;          // a handle kept past its callback (see staleHandleIsCaught)

class Meter : NativeWidget {
    int value = 3;      // 0..10, the state of one meter
    int paints = 0;

    // runs once for each new node
    void create(Widget@ w) {
        value = int(w.getProperty(ui.engine.types.intern("level")).integer);
    }

    bool measure(Widget@ w, float availableWidth, float availableHeight, float &out width, float &out height) {
        width = 220;
        height = 36;
        return true;
    }

    void paint(Widget@ w, Painter@ p) {
        WidgetState s = w.getState();
        @kept = p;
        paints++;
        totalPaints++;
        uint color = 0xFF39C27A;
        // the app sets fail="true" to show what a script error does: the
        // widget stops drawing and a diagnostic names this line
        bool failing = w.getProperty(ui.engine.types.intern("fail")).integer != 0;
        if (failing) throw("forced failure");
        p.rect(Rect(0, 0, s.width, s.height), 6, 0xFF1B1F24);
        float step = (s.width - 8) / 10;
        for (int i = 0; i < 10; i++) {
            uint c = i < value ? color : 0xFF2C333B;
            p.rect(Rect(4 + i * step, 4, step - 3, s.height - 8), 3, c);
        }
        p.border(Rect(0, 0, s.width, s.height), 6, 1, s.focused ? 0xFF7DFFB0 : 0xFF3A424C);
    }

    bool event(Widget@ w, const WidgetEvent &in e) {
        if (e.type == RF_WIDGET_EVENT_WHEEL) {
            set(w, value + (e.dy < 0 ? 1 : -1));
            return true;
        }
        if (e.type == RF_WIDGET_EVENT_POINTER_DOWN) {
            set(w, value + 1);
            return true;
        }
        return false;
    }

    void access(Widget@ w, AccessBuilder@ b) {
        WidgetState s = w.getState();
        b.begin(1, "meter", "Level", Rect(0, 0, s.width, s.height));
        b.setValue("" + value);
        b.end();
    }

    void set(Widget@ w, int v) {
        value = v < 0 ? 0 : (v > 10 ? 10 : v);
        w.emit("meter.changed", Value(int64(value)));
        w.requestRepaint();
    }
}

void load() {
    // the node type: a box with two properties of its own
    TypeCreateInfo info;
    info.name = "level-meter";
    info.base = "box";
    PropertyDesc level;
    level.name = "level";
    level.valueType = RF_VALUE_TYPE_INT;
    level.flags = RF_PROPERTY_PAINT_BIT;
    level.defaultValue = Value(int64(3));
    info.properties.insertLast(level);
    PropertyDesc fail;
    fail.name = "fail";
    fail.valueType = RF_VALUE_TYPE_BOOL;
    fail.flags = RF_PROPERTY_PAINT_BIT;
    fail.defaultValue = Value(false);
    info.properties.insertLast(fail);
    ui.engine.types.registerWidget(info, "Meter");

    if (ui.getNodeById("meters").isNull()) {
        Node box = ui.loadMarkup("""
            <box id="meters" style="flex-direction: column; gap: 10; padding: 24">
              <text>Level meters: a native widget class written in AngelScript</text>
              <level-meter id="meter-a" level="3"/>
              <level-meter id="meter-b" level="7"/>
              <text id="meter-status"/>
            </box>""");
        ui.getNodeById("host-main").appendChild(box);
    }
}

void onAction(const Action &in a) {
    if (a.name == "meter.changed") {
        lastValue = int(a.payload.integer);
        ui.getNodeById("meter-status").set("text", Value("Level: " + lastValue));
    }
}

// A Painter is valid only during paint. Using one later throws a script
// exception instead of touching freed memory. Called by the test.
bool staleHandleIsCaught() {
    try {
        kept.rect(Rect(0, 0, 1, 1), 0, 0xFFFFFFFF);
    } catch {
        lastError = getExceptionInfo();
        return true;
    }
    return false;
}
