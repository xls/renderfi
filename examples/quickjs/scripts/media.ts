// Media queries from TypeScript: window.matchMedia as on the web, and a media
// signal that the markup reads.
//   out/quickjs/rf_qjs_host --window examples/quickjs/scripts/media.ts

// region: ts-media
// window.matchMedia works as in a browser: code like React's useMediaQuery
// ports as it is. The listener runs once per change, after a resize.
const phone = window.matchMedia("(width < 600px)");
let layout = phone.matches ? "phone" : "desktop";
let changes = 0;

export function load(): void {
    // a media signal: the markup reads media.narrow, no code runs on a resize
    ui.styles.setMediaSignal({ name: "narrow", query: "(width < 600px)" });
    if (!ui.getNodeById("media-panel")) {
        const panel = ui.loadMarkup(`
            <box id="media-panel" style="flex-direction: column; gap: 8; padding: 24">
              <text id="media-layout">{media.narrow ? "Tabs at the bottom" : "A side bar"}</text>
            </box>`);
        ui.getNodeById("host-main")!.appendChild(panel);
    }
    phone.addEventListener("change", (e) => {
        layout = e.matches ? "phone" : "desktop";
        changes++;
    });
}
// endregion

export function layoutNow(): string {
    return layout + " " + changes + " " + phone.matches;
}

export function badQuery(): string {
    try {
        matchMedia("(widht < 600px)");
        return "no error";
    } catch (e) {
        return e instanceof SyntaxError ? "SyntaxError: " + e.message : "another error: " + e;
    }
}
