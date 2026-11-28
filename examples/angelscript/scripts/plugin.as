// An editor plugin: it adds a "Lights" dock panel with a property grid for a
// type the script defines, and a menu item that shows the panel. Run it
// with an editor that has a dock (modeler.as):
//   out/angelscript/rf_as_host --window examples/angelscript/scripts/modeler.as examples/angelscript/scripts/plugin.as
// The host gives each plugin an owner: everything made in load() (the panel,
// the menu item, the schema) goes away when the plugin is unloaded, and a hot
// reload keeps the panel where the user docked it.

// The plugin's own data type, shown in the property grid.
class Light {
    string name = "Key light";
    float intensity = 1.5;
    bool enabled = true;
    uint color = 0xFFFFE0B0;
}

Light light;
int edits = 0;          // read by the test
bool loaded = false;

void load() {
    // the type, as the property grid sees it
    array<PropertyField> fields;
    fields.insertLast(field("name", "Name", RF_PROPERTY_FIELD_TEXT));
    PropertyField intensity = field("intensity", "Intensity", RF_PROPERTY_FIELD_NUMBER);
    intensity.minValue = 0;
    intensity.maxValue = 10;
    intensity.step = 0.1;
    fields.insertLast(intensity);
    fields.insertLast(field("enabled", "Enabled", RF_PROPERTY_FIELD_BOOL));
    fields.insertLast(field("color", "Color", RF_PROPERTY_FIELD_COLOR));
    ui.setPropertySchema("light", fields);

    // the panel: found again after a reload, else made and docked
    if (ui.getNodeById("lights-panel").isNull()) {
        Node panel = ui.loadMarkup("""
            <dock-panel id="lights-panel" title="Lights" style="flex-direction: column">
              <property-grid id="lights-grid" schema="light" on-change="lights.props" style="flex-grow: 1"/>
            </dock-panel>""");
        Node area = ui.getNodeById("area-right");
        if (area.isNull()) {
            // no editor dock: show the panel in the host's main box
            ui.appendChild(ui.getNodeById("host-main"), panel);
        } else {
            // a new area under the editor's properties: added next to what
            // is there (RF_DOCK_ZONE_CENTER would add a tab and show it in front)
            ui.dockMovePanel(panel, area, RF_DOCK_ZONE_BOTTOM);
        }
    }
    // the menu item, in the editor's View menu
    if (ui.getNodeById("lights-menu").isNull()) {
        Node menu = ui.getNodeById("menu-view");
        if (!menu.isNull()) {
            Node item = ui.loadMarkup("""<menu-item id="lights-menu" on-click="lights.show">Lights</menu-item>""");
            ui.appendChild(menu, item);
        }
    }
    // a new property-grid takes values after its first update: show them
    // when this one-shot timer comes back as an action
    ui.setTimer("lights.refresh", 1, false);
    loaded = true;
}

void unload() {
    print("lights plugin: unloaded after " + edits + " edits");
}

PropertyField field(const string &in id, const string &in label, PropertyFieldKind kind) {
    PropertyField f;
    f.id = id;
    f.label = label;
    f.kind = kind;
    f.category = "Light";
    f.precision = -1;
    return f;
}

void show() {
    Node grid = ui.getNodeById("lights-grid");
    array<Value> v = {Value(light.name)};
    ui.propertyGridSetValues(grid, "name", v);
    v[0] = Value(double(light.intensity));
    ui.propertyGridSetValues(grid, "intensity", v);
    v[0] = Value(light.enabled);
    ui.propertyGridSetValues(grid, "enabled", v);
    Value c;
    c.type = RF_VALUE_TYPE_COLOR;
    c.integer = light.color;
    v[0] = c;
    ui.propertyGridSetValues(grid, "color", v);
}

void onAction(const Action &in a) {
    if (a.name == "lights.refresh") {
        show();
    } else if (a.name == "lights.show") {
        ui.dockActivatePanel(ui.getNodeById("lights-panel"));
    } else if (a.name == "lights.props") {
        PropertyEvent e;
        while (ui.propertyGridNextEvent(ui.getNodeById("lights-grid"), e)) {
            if (e.type != RF_PROPERTY_EVENT_CHANGE) continue;
            if (e.field == "name") light.name = e.value.string_;
            else if (e.field == "intensity") light.intensity = e.value.number[0];
            else if (e.field == "enabled") light.enabled = e.value.integer != 0;
            else if (e.field == "color") light.color = uint(e.value.integer);
            if (e.commit) edits++;
        }
        show();
    }
}

// Called by the test: set a value as the user would, through the grid.
void setIntensity(float v) {
    light.intensity = v;
    edits++;
    show();
}
