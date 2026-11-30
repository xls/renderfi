// Media queries from AngelScript: a MediaQueryList (the web's matchMedia),
// and a media signal that the markup reads.
//   out/angelscript/rf_as_host --window examples/angelscript/scripts/media.as

// region: as-media
int changes = 0;
bool phoneNow = false;

void load() {
    // a media signal: the markup reads media.narrow, no code runs on a resize
    MediaSignalInfo narrow;
    narrow.name = "narrow";
    narrow.query = "(width < 600px)";
    ui.styles.setMediaSignal(narrow);
    if (ui.getNodeById("media-panel").isNull()) {
        Node panel = ui.loadMarkup("""
            <box id="media-panel" style="flex-direction: column; gap: 8; padding: 24">
              <text id="media-layout">{media.narrow ? "Tabs at the bottom" : "A side bar"}</text>
            </box>""");
        ui.getNodeById("host-main").appendChild(panel);
    }
    // a MediaQueryList, like window.matchMedia; a watch on it is the change event
    MediaQueryList phone(ui, "(width < 600px)");
    phoneNow = phone.matches();
    WatchInfo info;
    info.kind = RF_WATCH_KIND_PATH;
    info.text = phone.path();
    ui.data.createWatch(info, phoneChanged);
}

void phoneChanged(const SignalChange &in change) {
    bool now = change.value.type == RF_VALUE_TYPE_BOOL && change.value.integer != 0;
    if (now != phoneNow) {
        phoneNow = now;
        changes++;
    }
}
// endregion
