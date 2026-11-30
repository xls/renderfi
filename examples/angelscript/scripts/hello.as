// Hello: a window with a button and a counter, written in AngelScript.
//   out/angelscript/rf_as_host --window examples/angelscript/scripts/hello.as
// Edit this file while it runs: the host reloads it, and the count stays
// (global variables of the same name and type are carried over).

int count = 0;

// the markup the panel was made from (carried over a reload)
string built = "";

const string MARKUP = """
    <box id="hello" style="flex-direction: column; gap: 12; padding: 24; align-items: flex-start">
      <text style="font-size: 20">Hello from AngelScript</text>
      <box style="flex-direction: row; gap: 8; align-items: center">
        <button id="count-button" on-click="hello.count"><text>Count</text></button>
        <button id="reset-button" on-click="hello.reset"><text>Reset</text></button>
        <button id="crash-button" on-click="hello.crash"><text>Crash</text></button>
      </box>
      <text id="count-label"/>
    </box>""";

// The host calls load() after every (re)load, with this plugin's owner
// current: what it makes belongs to the plugin. load() keeps the panel of
// the last load (with its focus) while the markup is the same, and builds it
// again when the markup changed, so an edit of the markup shows at once.
void load() {
    Node panel = ui.getNodeById("hello");
    if (!panel.isNull() && built != MARKUP) {
        panel.destroy();
        panel = Node();
    }
    if (panel.isNull()) {
        panel = ui.loadMarkup(MARKUP);
        ui.getNodeById("host-main").appendChild(panel);
        built = MARKUP;
    }
    show();
}

void show() {
    ui.getNodeById("count-label").set("text", Value("Count: " + count));
}

// Every action of the UI comes here (the host calls onAction of each plugin).
void onAction(const Action &in a) {
    if (a.name == "hello.count") {
        count++;
        show();
    } else if (a.name == "hello.reset") {
        count = 0;
        show();
    } else if (a.name == "hello.crash") {
        // a script error: the host reports it as a diagnostic and goes on
        Node nothing;
        nothing.set("text", Value("never"));
    }
}
