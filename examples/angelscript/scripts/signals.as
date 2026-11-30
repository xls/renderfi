// Signals from AngelScript: the state is in signals, the markup reads them,
// and the script writes them. No code here sets a text or a class.
//   out/angelscript/rf_as_host --window examples/angelscript/scripts/signals.as

// region: as-signals
int saves = 0;

// the markup the panel was made from (carried over a reload)
string built = "";

const string MARKUP = """
    <box id="cart" style="flex-direction: column; gap: 8; padding: 24; align-items: flex-start">
      <text id="cart-count">{cart.count} {plural(cart.count, "item", "items")}</text>
      <text id="cart-total">Total: {cart.total}</text>
      <text id="cart-note" class={cart.total > 20 ? "big" : "small"}>{cart.note}</text>
      <button id="cart-add" on-click="cart.add"><text>Add</text></button>
    </box>""";

void load() {
    Node panel = ui.getNodeById("cart");
    if (!panel.isNull() && built != MARKUP) {
        panel.destroy();
        panel = Node();
    }
    if (panel.isNull()) {
        panel = ui.loadMarkup(MARKUP);
        ui.getNodeById("host-main").appendChild(panel);
        built = MARKUP;
    }
    // typed handles: a signal that has a value keeps it (after a reload too)
    IntSignal count(ui, "cart.count", 0);
    FloatSignal price(ui, "cart.price", 7.5);
    StringSignal note(ui, "cart.note", "empty");
    // a value that follows from other values is a computed signal, not code
    ui.data.setComputed("cart.total", "cart.count * cart.price");
    // a watch: for work outside the UI (here: count the saves)
    WatchInfo info;
    info.kind = RF_WATCH_KIND_PATH;
    info.text = "cart.total";
    ui.data.createWatch(info, saved);
}

void saved(const SignalChange &in change) {
    saves++;
}

void onAction(const Action &in a) {
    if (a.name == "cart.add") {
        IntSignal count(ui, "cart.count");
        count = count.get() + 1;
        ui.data.set("cart.note", Value(count.get() > 2 ? "full" : "some"));
    }
}
// endregion
