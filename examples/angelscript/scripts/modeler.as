// The start of a modeler written in AngelScript: a dock with an outliner
// (tree-view), a 3D viewport (a render target with a scene) and a property
// panel (property-grid) for the selected object. The scene is plain script
// data; the UI shows it. Everything here goes through the generated C API
// bindings, so the path to a full modeler is more of the same: more panels,
// more tools, undo steps (ui.undo.push), plugins (see plugin.as).
//   out/angelscript/rf_as_host --window examples/angelscript/scripts/modeler.as examples/angelscript/scripts/plugin.as

class SceneObject {
    string name;
    float x, y, z;
    float size = 1;
    uint color = 0xFFB0B8C0;
}

array<SceneObject@> objects;
array<uint> items;      // the tree item of each object
int selected = -1;
int viewportRenders = 0; // read by the test

const uint NO_ITEM = 0xFFFFFFFF;

// The app's own look, on top of the widgets' skin (rfEnableWidgets loads
// the default skin; ui.styles.setSkin(RF_SKIN_HARBOR) would pick another). The
// colors are the skin's theme variables, so a skin or a light scheme changes
// them too. It belongs to this plugin's owner, like everything in load().
const string STYLE = """
    #modeler { flex-direction: column; flex-grow: 1; background-color: var(--rf-bg); color: var(--rf-fg); font-size: 12 }
    #menu { height: 26; flex-shrink: 0; padding: 0 8; gap: 2; background-color: var(--rf-header) }
    #menu > .brand { font-weight: bold; color: var(--rf-accent); margin: 0 12 0 0; align-self: center }
    #dock { flex-grow: 1 }
    dock-panel { flex-direction: column }
    #outliner, #props { flex-grow: 1 }
    #viewport { flex-grow: 1; background-color: var(--rf-bg) }
    .statusbar { height: 22; flex-shrink: 0; flex-direction: row; align-items: center; gap: 16; padding: 0 10;
                 background-color: var(--rf-header); color: var(--rf-muted) }
""";

void load() {
    ui.styles.set("modeler", STYLE);
    if (ui.getNodeById("modeler").isNull()) {
        Node shell = ui.loadMarkup("""
            <box id="modeler">
              <menu-bar id="menu">
                <text class="brand">Modeler</text>
                <menu title="Object">
                  <menu-item on-click="modeler.add">Add cube</menu-item>
                  <menu-item on-click="modeler.delete">Delete</menu-item>
                </menu>
                <menu id="menu-view" title="View"/>
              </menu-bar>
              <dock id="dock" style="flex-grow: 1">
                <dock-split axis="row">
                  <dock-area id="area-left" size="200">
                    <dock-panel id="outliner-panel" title="Outliner">
                      <tree-view id="outliner" row-height="22" on-change="outliner.select"/>
                    </dock-panel>
                  </dock-area>
                  <dock-area id="area-center">
                    <dock-panel id="viewport-panel" title="Viewport">
                      <image id="viewport" src="viewport" fit="contain"/>
                    </dock-panel>
                  </dock-area>
                  <dock-area id="area-right" size="260">
                    <dock-panel id="props-panel" title="Properties">
                      <property-grid id="props" schema="object" on-change="props"/>
                    </dock-panel>
                  </dock-area>
                </dock-split>
              </dock>
              <box class="statusbar"><text>AngelScript modeler</text></box>
            </box>""");
        ui.getNodeById("host-main").appendChild(shell);
        ui.getNodeById("dock").dock.attach();
    }
    defineSchema();
    makeCube();
    ui.targets.create("viewport", 640, 400);
    if (objects.length() == 0) {
        add("Cube", 0, 0, 0, 1, 0xFFB0B8C0);
        add("Pillar", -2.2, 0.5, 0, 0.6, 0xFF7FA8D8);
        add("Box", 2.0, -0.2, 0.5, 0.8, 0xFFD89A6A);
    }
    rebuildOutliner();
    if (selected < 0) selected = 0;
    renderViewport();
    // a new property-grid takes values after its first update: show them
    // when this one-shot timer comes back as an action
    ui.setTimer("modeler.show", 1, false);
}

void add(const string &in name, float x, float y, float z, float size, uint color) {
    SceneObject o;
    o.name = name;
    o.x = x;
    o.y = y;
    o.z = z;
    o.size = size;
    o.color = color;
    objects.insertLast(o);
}

// What the property panel shows: a schema, like a reflected class.
void defineSchema() {
    array<PropertyField> fields;
    fields.insertLast(field("name", "Name", RF_PROPERTY_FIELD_TEXT, "Object"));
    fields.insertLast(field("position", "Position", RF_PROPERTY_FIELD_VEC3, "Transform"));
    PropertyField size = field("size", "Size", RF_PROPERTY_FIELD_NUMBER, "Transform");
    size.minValue = 0.1;
    size.maxValue = 10;
    size.step = 0.1;
    fields.insertLast(size);
    fields.insertLast(field("color", "Color", RF_PROPERTY_FIELD_COLOR, "Look"));
    ui.data.setPropertySchema("object", fields);
}

PropertyField field(const string &in id, const string &in label, PropertyFieldKind kind, const string &in category) {
    PropertyField f;
    f.id = id;
    f.label = label;
    f.kind = kind;
    f.category = category;
    f.precision = -1;
    return f;
}

void rebuildOutliner() {
    Node outliner = ui.getNodeById("outliner");
    outliner.tree.clear(0);
    items.resize(0);
    for (uint i = 0; i < objects.length(); i++) items.insertLast(outliner.tree.addItem(NO_ITEM, objects[i].name));
}

void select(int i) {
    if (i < 0 || i >= int(objects.length())) return;
    selected = i;
    showProperties();
    renderViewport();
}

void showProperties() {
    Node grid = ui.getNodeById("props");
    SceneObject@ o = objects[selected];
    array<Value> v = {Value(o.name)};
    grid.propertyGrid.setValues("name", v);
    Value pos;
    pos.type = RF_VALUE_TYPE_EDGES;
    pos.number[0] = o.x;
    pos.number[1] = o.y;
    pos.number[2] = o.z;
    v[0] = pos;
    grid.propertyGrid.setValues("position", v);
    v[0] = Value(double(o.size));
    grid.propertyGrid.setValues("size", v);
    Value c;
    c.type = RF_VALUE_TYPE_COLOR;
    c.integer = o.color;
    v[0] = c;
    grid.propertyGrid.setValues("color", v);
}

// ---- the viewport: one cube mesh, drawn once per object ----

void makeCube() {
    array<MeshVertex> vs;
    array<uint> idx;
    // 6 faces of 4 vertices with their normal
    array<float> n = {1,0,0, -1,0,0, 0,1,0, 0,-1,0, 0,0,1, 0,0,-1};
    for (uint f = 0; f < 6; f++) {
        float nx = n[f * 3], ny = n[f * 3 + 1], nz = n[f * 3 + 2];
        // two axes across the face
        float ux = ny, uy = nz, uz = nx;
        float wx = uy * nz - uz * ny, wy = uz * nx - ux * nz, wz = ux * ny - uy * nx;
        uint base = vs.length();
        for (int k = 0; k < 4; k++) {
            float a = (k == 1 || k == 2) ? 1 : -1;
            float b = (k >= 2) ? 1 : -1;
            MeshVertex v;
            v.position[0] = 0.5 * (nx + a * ux + b * wx);
            v.position[1] = 0.5 * (ny + a * uy + b * wy);
            v.position[2] = 0.5 * (nz + a * uz + b * wz);
            v.normal[0] = nx;
            v.normal[1] = ny;
            v.normal[2] = nz;
            vs.insertLast(v);
        }
        array<uint> quad = {base, base + 1, base + 2, base, base + 2, base + 3};
        for (uint q = 0; q < 6; q++) idx.insertLast(quad[q]);
    }
    ui.targets.createMesh("cube", vs, idx);
}

void renderViewport() {
    Scene3d scene;
    scene.clearColor = 0xFF20242A;
    scene.ambient = 0xFF404040;
    scene.light[0] = -0.4;
    scene.light[1] = -1;
    scene.light[2] = -0.6;
    array<float>@ view = lookAt(4, 3, 6);
    array<float>@ projection = perspective(0.9, 640.0 / 400.0, 0.1, 100);
    for (int i = 0; i < 16; i++) {
        scene.view[i] = view[i];
        scene.projection[i] = projection[i];
    }
    array<Draw3d> draws;
    for (uint i = 0; i < objects.length(); i++) {
        SceneObject@ o = objects[i];
        Draw3d d;
        d.mesh = "cube";
        d.shade = RF_SHADE_LIT;
        d.cull = RF_CULL_BACK;
        d.depthTest = true;
        d.depthWrite = true;
        d.color = o.color;
        for (int k = 0; k < 16; k++) d.model[k] = 0;
        d.model[0] = o.size;
        d.model[5] = o.size;
        d.model[10] = o.size;
        d.model[12] = o.x;
        d.model[13] = o.y;
        d.model[14] = o.z;
        d.model[15] = 1;
        draws.insertLast(d);
        if (int(i) == selected) {
            // the selection: an outline (front faces culled, pushed out)
            Draw3d outline = d;
            outline.color = 0xFFFFB000;
            outline.shade = RF_SHADE_FLAT;
            outline.cull = RF_CULL_FRONT;
            outline.inflate = 2;
            draws.insertLast(outline);
        }
    }
    ui.targets.setScene("viewport", scene, draws);
    viewportRenders++;
}

// A view matrix (column-major) for a camera at e that looks at the origin, y up.
array<float>@ lookAt(float ex, float ey, float ez) {
    float fx = -ex, fy = -ey, fz = -ez;
    float fl = sqrt(fx * fx + fy * fy + fz * fz);
    fx /= fl; fy /= fl; fz /= fl;
    float sx = fy * 0 - fz * 1, sy = fz * 0 - fx * 0, sz = fx * 1 - fy * 0;
    float sl = sqrt(sx * sx + sy * sy + sz * sz);
    sx /= sl; sy /= sl; sz /= sl;
    float ux = sy * fz - sz * fy, uy = sz * fx - sx * fz, uz = sx * fy - sy * fx;
    array<float> m = {sx, ux, -fx, 0, sy, uy, -fy, 0, sz, uz, -fz, 0,
                      -(sx * ex + sy * ey + sz * ez), -(ux * ex + uy * ey + uz * ez), fx * ex + fy * ey + fz * ez, 1};
    return m;
}

// A projection matrix (column-major, depth 0..1, Vulkan style).
array<float>@ perspective(float fovy, float aspect, float near, float far) {
    float f = 1 / tan(fovy / 2);
    array<float> m(16, 0);
    m[0] = f / aspect;
    m[5] = -f;       // y down in the target
    m[10] = far / (near - far);
    m[11] = -1;
    m[14] = near * far / (near - far);
    return m;
}

// ---- actions ----

void onAction(const Action &in a) {
    if (a.name == "modeler.show") {
        select(selected);
    } else if (a.name == "outliner.select") {
        array<uint>@ sel = ui.getNodeById("outliner").tree.getSelection();
        if (sel.length() > 0) select(items.find(sel[0]));
    } else if (a.name == "props") {
        PropertyEvent e;
        while (ui.getNodeById("props").propertyGrid.nextEvent(e)) {
            if (e.type == RF_PROPERTY_EVENT_CHANGE) apply(e);
        }
    } else if (a.name == "modeler.add") {
        add("Cube " + (objects.length() + 1), 0, 1.2, 0, 0.5, 0xFF9AD86A);
        rebuildOutliner();
        select(objects.length() - 1);
    } else if (a.name == "modeler.delete" && selected >= 0) {
        objects.removeAt(selected);
        rebuildOutliner();
        selected = -1;
        select(0);
    }
}

void apply(const PropertyEvent &in e) {
    if (selected < 0) return;
    SceneObject@ o = objects[selected];
    if (e.field == "name") {
        o.name = e.value.string_;
        rebuildOutliner();
    } else if (e.field == "position") {
        o.x = e.value.number[0];
        o.y = e.value.number[1];
        o.z = e.value.number[2];
    } else if (e.field == "size") {
        o.size = e.value.number[0];
    } else if (e.field == "color") {
        o.color = uint(e.value.integer);
    }
    renderViewport();
}
