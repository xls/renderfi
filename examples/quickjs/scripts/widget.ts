// A native widget written in TypeScript: a level meter that draws itself,
// takes the mouse wheel and clicks, and tells the app about changes.
//   out/quickjs/rf_qjs_host --window examples/quickjs/scripts/widget.ts
// The class is registered under this plugin's owner. Edit the drawing while
// it runs: the host reloads the file, the type is registered again, and each
// meter keeps its level (its own fields are carried over).

let totalPaints = 0; // read by the test
let lastValue = 0; // the level the app last heard of
let kept: rf.Painter | null = null; // a handle kept past its callback (the test uses it)

// region: ts-widget
class Meter implements rf.NativeWidget {
    value = 3; // 0..10, the state of one meter
    paints = 0;

    // runs once for each new node
    create(w: rf.Widget): void {
        this.value = Number(w.getProperty("level"));
    }

    measure(w: rf.Widget, availableWidth: number, availableHeight: number) {
        return { width: 220, height: 36 };
    }

    paint(w: rf.Widget, p: rf.Painter): void {
        const s = w.getState();
        kept = p;
        this.paints++;
        totalPaints++;
        // the app sets fail="true" to show what a script error does: the
        // widget stops drawing and a diagnostic names this line
        if (w.getProperty("fail")) throw new Error("forced failure");
        p.rect({ x: 0, y: 0, width: s.width, height: s.height }, 6, 0xff1b1f24);
        const step = (s.width - 8) / 10;
        for (let i = 0; i < 10; i++) {
            p.rect({ x: 4 + i * step, y: 4, width: step - 3, height: s.height - 8 }, 3, i < this.value ? 0xff39c27a : 0xff2c333b);
        }
        p.border({ x: 0, y: 0, width: s.width, height: s.height }, 6, 1, s.focused ? 0xff7dffb0 : 0xff3a424c);
    }

    event(w: rf.Widget, e: rf.WidgetEvent): boolean {
        if (e.type === "wheel") {
            this.set(w, this.value + (e.dy < 0 ? 1 : -1));
            return true;
        }
        if (e.type === "pointerDown") {
            this.set(w, this.value + 1);
            return true;
        }
        return false;
    }

    access(w: rf.Widget, b: rf.AccessBuilder): void {
        const s = w.getState();
        b.begin(1, "meter", "Level", { x: 0, y: 0, width: s.width, height: s.height });
        b.setValue(String(this.value));
        b.end();
    }

    set(w: rf.Widget, v: number): void {
        this.value = Math.max(0, Math.min(10, v));
        w.emit("meter.changed", this.value);
        w.requestRepaint();
    }
}

export function load(): void {
    // the node type: a box with two properties of its own
    ui.engine.types.registerWidget(
        {
            name: "level-meter",
            base: "box",
            properties: [
                { name: "level", valueType: "int", flags: ["paint"], defaultValue: 3 },
                { name: "fail", valueType: "bool", flags: ["paint"], defaultValue: false },
            ],
        },
        Meter,
    );
    // endregion
    if (!ui.getNodeById("meters")) {
        const panel = ui.loadMarkup(`
            <box id="meters" style="flex-direction: column; gap: 8; padding: 24; align-items: flex-start">
              <level-meter id="meter-a" level="4"/>
              <level-meter id="meter-b" level="7"/>
            </box>`);
        ui.getNodeById("host-main")!.appendChild(panel);
    }
}

export function onAction(a: rf.Action): void {
    if (a.name === "meter.changed") lastValue = Number(a.payload);
}

// A painter used after its callback: the bindings throw, not crash.
export function useKeptPainter(): string {
    try {
        kept?.rect({ x: 0, y: 0, width: 1, height: 1 }, 0, 0);
        return "no error";
    } catch (e) {
        return String(e);
    }
}

export function paints(): number {
    return totalPaints;
}
