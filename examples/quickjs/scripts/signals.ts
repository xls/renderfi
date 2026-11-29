// Signals from TypeScript: the state is in signals, the markup reads them,
// and the script writes them. No code here sets a text or a class.
//   out/quickjs/rf_qjs_host --window examples/quickjs/scripts/signals.ts

// region: ts-signals
let saves = 0;

// typed handles: a signal that has a value keeps it (after a reload too)
const count = ui.data.signal<number>("cart.count", 0);
const note = ui.data.signal<string>("cart.note", "empty");

export function load(): void {
    if (!ui.getNodeById("cart")) {
        const panel = ui.loadMarkup(`
            <box id="cart" style="flex-direction: column; gap: 8; padding: 24; align-items: flex-start">
              <text id="cart-count">{cart.count} {plural(cart.count, "item", "items")}</text>
              <text id="cart-total">Total: {cart.total}</text>
              <text id="cart-note" class={cart.total > 20 ? "big" : "small"}>{cart.note}</text>
              <button id="cart-add" on-click="cart.add"><text>Add</text></button>
            </box>`);
        ui.getNodeById("host-main")!.appendChild(panel);
    }
    ui.data.set("cart.price", 7.5);
    // a value that follows from other values is a computed signal, not code
    ui.data.setComputed("cart.total", "cart.count * cart.price");
    // a watch: for work outside the UI (here: count the saves)
    ui.data.createWatch({ kind: "path", text: "cart.total" }, () => saves++);
}

export function onAction(a: rf.Action): void {
    if (a.name === "cart.add") {
        count.value = count.value + 1;
        note.value = count.value > 2 ? "full" : "some";
    }
}
// endregion

export function savesSoFar(): number {
    return saves;
}
