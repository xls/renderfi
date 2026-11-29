// Hello: a window with a button and a counter, written in TypeScript.
//   out/quickjs/rf_qjs_host --window examples/quickjs/scripts/hello.ts
// Edit this file while it runs: the host reloads it, and the count stays
// (the top-level `let`s and `var`s are carried over).

let count = 0;

// The host calls load() after every (re)load, with this plugin's owner
// current: what it makes belongs to the plugin. So load() finds its nodes
// again first and makes them only when they are not there.
export function load(): void {
    let panel = ui.getNodeById("hello");
    if (!panel) {
        panel = ui.loadMarkup(`
            <box id="hello" style="flex-direction: column; gap: 12; padding: 24; align-items: flex-start">
              <text style="font-size: 20">Hello from TypeScript</text>
              <box style="flex-direction: row; gap: 8; align-items: center">
                <button id="count-button" on-click="hello.count"><text>Count</text></button>
                <button id="reset-button" on-click="hello.reset"><text>Reset</text></button>
                <button id="crash-button" on-click="hello.crash"><text>Crash</text></button>
              </box>
              <text id="count-label"/>
            </box>`);
        ui.getNodeById("host-main")!.appendChild(panel);
    }
    show();
}

function show(): void {
    ui.getNodeById("count-label")?.set("text", "Count: " + count);
}

// Every action of the UI comes here (the host calls onAction of each plugin).
export function onAction(a: rf.Action): void {
    if (a.name === "hello.count") {
        count++;
        show();
    } else if (a.name === "hello.reset") {
        count = 0;
        show();
    } else if (a.name === "hello.crash") {
        // a script error: the host reports it as a diagnostic and goes on
        const gone = ui.loadMarkup("<box/>");
        gone.destroy();
        gone.set("text", "never");
    }
}
