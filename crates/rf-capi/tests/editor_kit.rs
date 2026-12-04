//! What an editor needs from rf-widgets, from C: docking, property grids
//! with values, events and an editor of the app's own type, context menus,
//! toasts and switching languages.
#![allow(non_snake_case)]

use renderfi_c::generated::*;
use renderfi_c::*;
use std::ffi::c_char;

fn s(text: &str) -> (*const c_char, usize) {
    (text.as_ptr() as *const c_char, text.len())
}

fn text_of(p: *const c_char, n: usize) -> String {
    String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(p.cast::<u8>(), n) }).into_owned()
}

/// A node of the type `name` (rfCreateNode with only the type).
unsafe fn make_node(ctx: RfContext, name: &str, pNode: *mut RfNode) -> RfResult {
    let mut ci: RfNodeCreateInfo = unsafe { std::mem::zeroed() };
    (ci.sType, ci.typeName, ci.typeNameLength) = (RF_STRUCTURE_TYPE_NODE_CREATE_INFO, name.as_ptr() as *const std::ffi::c_char, name.len());
    unsafe { rfCreateNode(ctx, &ci, pNode) }
}

unsafe fn setup(markup: &str) -> (RfContext, RfNode) {
    let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 1 };
    let mut ctx: RfContext = std::ptr::null_mut();
    unsafe {
        assert_eq!(rfCreateContext(&ci, &mut ctx), RF_SUCCESS);
        assert_eq!(rfEnableWidgets(ctx), RF_SUCCESS);
        let mut root = 0;
        assert_eq!(rfLoadMarkup(ctx, markup.as_ptr() as *const c_char, markup.len(), &mut root), RF_SUCCESS, "{}", last_error());
        assert_eq!(rfSetRoot(ctx, root), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 600.0, 400.0), RF_SUCCESS);
        (ctx, root)
    }
}

fn last_error() -> String {
    let (mut p, mut n) = (std::ptr::null(), 0usize);
    unsafe { rfGetLastError(std::ptr::null_mut(), &mut p, &mut n) };
    if p.is_null() { String::new() } else { text_of(p, n) }
}

unsafe fn node(ctx: RfContext, id: &str) -> RfNode {
    let mut n: RfNode = 0;
    let (p, l) = s(id);
    assert_eq!(unsafe { rfGetNodeById(ctx, p, l, &mut n) }, RF_SUCCESS, "#{id}");
    n
}

unsafe fn layout(ctx: RfContext, dock: RfNode) -> String {
    let (mut p, mut n) = (std::ptr::null(), 0usize);
    assert_eq!(unsafe { rfDockSaveLayout(ctx, dock, &mut p, &mut n) }, RF_SUCCESS);
    text_of(p, n)
}

fn string_value(text: &str) -> RfValue {
    RfValue { r#type: RF_VALUE_TYPE_STRING, unit: 0, integer: 0, number: [0.0; 4], string: text.as_ptr() as *const c_char, stringLength: text.len() }
}

#[test]
fn a_dock_from_c_with_a_plugin_panel() {
    unsafe {
        let markup = r#"<dock id="dock" style="width: 600; height: 400">
            <dock-split axis="row">
              <dock-area id="left" size="200"><dock-panel id="outliner" title="Outliner"/></dock-area>
              <dock-area id="main"><dock-panel id="view" title="View"/><dock-panel id="log" title="Log"/></dock-area>
            </dock-split>
          </dock>"#;
        let (ctx, _) = setup(markup);
        let dock = node(ctx, "dock");
        assert_eq!(rfDockAttach(ctx, dock), RF_SUCCESS, "{}", last_error());
        assert_eq!(rfDockAttach(ctx, dock), RF_SUCCESS, "again: nothing happens");
        assert_eq!(rfDockActivatePanel(ctx, node(ctx, "outliner")), RF_SUCCESS);
        let first = layout(ctx, dock);
        assert!(first.contains("[outliner]") && first.contains("[view,log]"), "{first}");

        // a plugin adds a panel as a new area right of the view
        let mut plugin: RfOwner = 0;
        let (pn, pl) = s("terrain");
        assert_eq!(rfCreateOwner(ctx, pn, pl, &mut plugin), RF_SUCCESS);
        assert_eq!(rfSetCurrentOwner(ctx, plugin, std::ptr::null_mut()), RF_SUCCESS);
        let mut panel = 0;
        assert_eq!(make_node(ctx, "dock-panel", &mut panel), RF_SUCCESS);
        let (id, idl) = s("id");
        assert_eq!(rfSetProperty(ctx, panel, rfIntern(ctx, id, idl), &string_value("terrain")), RF_SUCCESS);
        assert_eq!(rfSetCurrentOwner(ctx, 0, std::ptr::null_mut()), RF_SUCCESS);
        assert_eq!(rfDockMovePanel(ctx, panel, node(ctx, "main"), RF_DOCK_ZONE_RIGHT), RF_SUCCESS, "{}", last_error());
        assert_eq!(rfUpdate(ctx, 600.0, 400.0), RF_SUCCESS);
        let with = layout(ctx, dock);
        assert!(with.contains("[terrain]"), "{with}");
        assert_eq!(rfDockToggleMaximize(ctx, panel), RF_SUCCESS);
        assert_eq!(rfDockToggleMaximize(ctx, panel), RF_SUCCESS);

        // the plugin goes: its panel leaves the dock, the layout is as before
        assert_eq!(rfDestroyOwner(ctx, plugin), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 600.0, 400.0), RF_SUCCESS);
        let after = layout(ctx, dock);
        assert!(!after.contains("terrain"), "{after}");

        // save and restore: move the log next to the outliner, then go back
        assert_eq!(rfDockMovePanel(ctx, node(ctx, "log"), node(ctx, "left"), RF_DOCK_ZONE_CENTER), RF_SUCCESS);
        assert!(layout(ctx, dock).contains("[outliner,log]"));
        let (l, ll) = s(&after);
        assert_eq!(rfDockRestoreLayout(ctx, dock, l, ll), RF_SUCCESS, "{}", last_error());
        assert_eq!(layout(ctx, dock), after);
        let (bad, badl) = s("row((");
        assert_eq!(rfDockRestoreLayout(ctx, dock, bad, badl), RF_ERROR_PARSE);
        // a panel removed by the app stays alive, detached
        let log = node(ctx, "log");
        assert_eq!(rfDockRemovePanel(ctx, log), RF_SUCCESS);
        let mut parent = 1;
        assert_eq!(rfGetParent(ctx, log, &mut parent), RF_EMPTY, "no parent");
        assert_eq!(parent, 0);
        assert_eq!(rfDockRemovePanel(ctx, log), RF_ERROR_INVALID_HANDLE, "not in a dock any more");
        rfDestroyContext(ctx);
    }
}

/// A zeroed field with what every field needs.
fn field(id: &'static str, label: &'static str, kind: RfPropertyFieldKind) -> RfPropertyField {
    let mut f: RfPropertyField = unsafe { std::mem::zeroed() };
    f.sType = RF_STRUCTURE_TYPE_PROPERTY_FIELD;
    (f.id, f.idLength) = s(id);
    (f.label, f.labelLength) = s(label);
    (f.category, f.categoryLength) = s("Light");
    f.kind = kind;
    f.precision = -1;
    f
}

#[test]
fn a_property_grid_for_a_script_type() {
    unsafe {
        let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 1 };
        let mut ctx: RfContext = std::ptr::null_mut();
        assert_eq!(rfCreateContext(&ci, &mut ctx), RF_SUCCESS);
        assert_eq!(rfEnableWidgets(ctx), RF_SUCCESS);
        // the script's own editor type: a value and an on-change property
        let mut props: [RfPropertyDesc; 2] = std::mem::zeroed();
        for (p, (name, ty)) in props.iter_mut().zip([("value", RF_VALUE_TYPE_EDGES), ("on-change", RF_VALUE_TYPE_STRING)]) {
            p.sType = RF_STRUCTURE_TYPE_PROPERTY_DESC;
            (p.name, p.nameLength) = s(name);
            p.valueType = ty;
            p.defaultValue.r#type = ty;
        }
        let mut info: RfTypeCreateInfo = std::mem::zeroed();
        info.sType = RF_STRUCTURE_TYPE_TYPE_CREATE_INFO;
        (info.name, info.nameLength) = s("curve-editor");
        (info.base, info.baseLength) = s("box");
        (info.pProperties, info.propertyCount) = (props.as_ptr(), 2);
        assert_eq!(rfRegisterType(ctx, &info, std::ptr::null_mut()), RF_SUCCESS, "{}", last_error());

        // the schema of a script type: a number, a choice and a vector with its own editor
        let mut power = field("power", "Power", RF_PROPERTY_FIELD_NUMBER);
        power.defaultValue.r#type = RF_VALUE_TYPE_FLOAT;
        power.defaultValue.number[0] = 10.0;
        let mut kind = field("kind", "Kind", RF_PROPERTY_FIELD_ENUM);
        (kind.options, kind.optionsLength) = s("point=Point|sun=Sun");
        let mut falloff = field("falloff", "Falloff", RF_PROPERTY_FIELD_VEC3);
        (falloff.editor, falloff.editorLength) = s("curve-editor");
        let fields = [power, kind, falloff];
        let (n, nl) = s("light");
        assert_eq!(rfSetPropertySchema(ctx, n, nl, fields.as_ptr(), 3), RF_SUCCESS);
        let markup = r#"<property-grid id="grid" schema="light" on-change="props" style="width: 300; height: 300"/>"#;
        let mut root = 0;
        assert_eq!(rfLoadMarkup(ctx, markup.as_ptr() as *const c_char, markup.len(), &mut root), RF_SUCCESS);
        assert_eq!(rfSetRoot(ctx, root), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 300.0, 300.0), RF_SUCCESS);
        let grid = node(ctx, "grid");

        // values from the app: two lights with different powers show as mixed
        let mut two = [RfValue { r#type: RF_VALUE_TYPE_FLOAT, unit: 0, integer: 0, number: [10.0, 0.0, 0.0, 0.0], string: std::ptr::null(), stringLength: 0 }; 2];
        two[1].number[0] = 20.0;
        let (p, pl) = s("power");
        assert_eq!(rfPropertyGridSetValues(ctx, grid, p, pl, two.as_ptr(), 2), RF_SUCCESS, "{}", last_error());
        let (f, fl) = s("falloff");
        let curve = RfValue { r#type: RF_VALUE_TYPE_EDGES, unit: 0, integer: 0, number: [0.0, 0.5, 1.0, 0.0], string: std::ptr::null(), stringLength: 0 };
        assert_eq!(rfPropertyGridSetValues(ctx, grid, f, fl, &curve, 1), RF_SUCCESS);
        assert_eq!(rfPropertyGridSetValues(ctx, grid, f, fl, &string_value("x"), 1), RF_ERROR_TYPE_MISMATCH);
        let (x, xl) = s("nothing");
        assert_eq!(rfPropertyGridSetValues(ctx, grid, x, xl, std::ptr::null(), 0), RF_ERROR_INVALID_ARGUMENT);
        assert_eq!(rfUpdate(ctx, 300.0, 300.0), RF_SUCCESS);
        // the falloff row has the script's editor with the value as edges
        let mut editor = 0;
        let (q, ql) = s("curve-editor");
        assert_eq!(rfQuerySelector(ctx, grid, q, ql, &mut editor), RF_SUCCESS);
        let mut v: RfValue = std::mem::zeroed();
        let (va, val) = s("value");
        assert_eq!(rfGetProperty(ctx, editor, rfIntern(ctx, va, val), &mut v), RF_SUCCESS);
        assert_eq!((v.r#type, v.number), (RF_VALUE_TYPE_EDGES, [0.0, 0.5, 1.0, 0.0]));

        // a paste is an edit by the user: one change with commit
        let mut e: RfPropertyEvent = std::mem::zeroed();
        assert_eq!(rfPropertyGridNextEvent(ctx, grid, &mut e), RF_EMPTY);
        let (k, kl) = s("kind");
        let (sun, sunl) = s("sun");
        assert_eq!(rfPropertyGridPaste(ctx, grid, k, kl, sun, sunl), RF_SUCCESS);
        let (moon, moonl) = s("moon");
        assert_eq!(rfPropertyGridPaste(ctx, grid, k, kl, moon, moonl), RF_EMPTY, "not a choice of the field");
        let (pw, pwl) = s("12.5");
        assert_eq!(rfPropertyGridPaste(ctx, grid, p, pl, pw, pwl), RF_SUCCESS);
        assert_eq!(rfPropertyGridNextEvent(ctx, grid, &mut e), RF_SUCCESS);
        assert_eq!((e.r#type, e.commit, e.component), (RF_PROPERTY_EVENT_CHANGE, 1, -1));
        assert_eq!(text_of(e.field, e.fieldLength), "kind");
        assert_eq!(text_of(e.value.string, e.value.stringLength), "sun");
        assert_eq!(rfPropertyGridNextEvent(ctx, grid, &mut e), RF_SUCCESS);
        assert_eq!(text_of(e.field, e.fieldLength), "power");
        assert_eq!((e.value.r#type, e.value.number[0]), (RF_VALUE_TYPE_FLOAT, 12.5));
        assert_eq!(e.oldValue.r#type, RF_VALUE_TYPE_NULL, "it was mixed");
        assert_eq!(rfPropertyGridNextEvent(ctx, grid, &mut e), RF_EMPTY);
        // the action says which kind of event it was
        assert_eq!(rfUpdate(ctx, 300.0, 300.0), RF_SUCCESS);
        let mut a: RfAction = std::mem::zeroed();
        let mut names = Vec::new();
        while rfNextAction(ctx, &mut a) == RF_SUCCESS {
            names.push((text_of(a.name, a.nameLength), text_of(a.eventName, a.eventNameLength)));
        }
        assert!(names.contains(&("props".to_string(), "change".to_string())), "{names:?}");
        rfDestroyContext(ctx);
    }
}

#[test]
fn context_menus_toasts_and_languages() {
    unsafe {
        let markup = r#"<box id="root" style="width: 600; height: 400">
            <context-menu id="menu"><menu-item id="item" on-click="view.frame">Frame</menu-item></context-menu>
            <text id="hello" text-key="hello">-</text>
            <text id="cancel" text-key="rf.cancel">Cancel</text>
          </box>"#;
        let (ctx, _) = setup(markup);
        let menu = node(ctx, "menu");
        assert_eq!(rfOpenContextMenu(ctx, menu, 50.0, 60.0), RF_SUCCESS, "{}", last_error());
        assert_eq!(rfOpenContextMenu(ctx, node(ctx, "hello"), 0.0, 0.0), RF_ERROR_INVALID_ARGUMENT, "not a context-menu");
        assert_eq!(rfUpdate(ctx, 600.0, 400.0), RF_SUCCESS);

        let (t, tl) = s("Saved");
        let (al, all) = s("Undo");
        let (an, anl) = s("edit.undo");
        let (ev, evl) = s("saved");
        let mut info: RfToastInfo = std::mem::zeroed();
        info.sType = RF_STRUCTURE_TYPE_TOAST_INFO;
        (info.text, info.textLength, info.kind) = (t, tl, RF_TOAST_SUCCESS);
        (info.actionLabel, info.actionLabelLength, info.actionName, info.actionNameLength) = (al, all, an, anl);
        (info.onEvent, info.onEventLength) = (ev, evl);
        let mut toast = 0;
        assert_eq!(rfShowToast(ctx, &info, &mut toast), RF_SUCCESS, "{}", last_error());
        assert_ne!(toast, 0);
        let bad = RfToastInfo { kind: 99, ..info };
        assert_eq!(rfShowToast(ctx, &bad, std::ptr::null_mut()), RF_ERROR_INVALID_ARGUMENT);
        let bad = RfToastInfo { sType: RF_STRUCTURE_TYPE_ACTION, ..info };
        assert_eq!(rfShowToast(ctx, &bad, std::ptr::null_mut()), RF_ERROR_INVALID_ARGUMENT, "sType");
        assert_eq!(rfShowToast(ctx, std::ptr::null(), std::ptr::null_mut()), RF_ERROR_INVALID_ARGUMENT, "no info");
        assert_eq!(rfDismissToast(ctx, toast), RF_SUCCESS);
        assert_eq!(rfDismissToast(ctx, toast), RF_ERROR_INVALID_HANDLE, "closing already");
        // a pile of one group, cleared by its key; the placement
        let (g, gl) = s("mail");
        (info.group, info.groupLength) = (g, gl);
        for _ in 0..3 {
            assert_eq!(rfShowToast(ctx, &info, std::ptr::null_mut()), RF_SUCCESS, "{}", last_error());
        }
        assert_eq!(rfSetToastPlacement(ctx, RF_TOAST_PLACEMENT_TOP_CENTER), RF_SUCCESS, "{}", last_error());
        assert_eq!(rfSetToastPlacement(ctx, 42), RF_ERROR_INVALID_ARGUMENT);
        assert_eq!(rfSetToastPlacement(ctx, RF_TOAST_PLACEMENT_DEFAULT), RF_SUCCESS);
        assert_eq!(rfClearToasts(ctx, g, gl), RF_SUCCESS, "{}", last_error());
        assert_eq!(rfClearToasts(ctx, std::ptr::null(), 0), RF_SUCCESS, "every toast");

        // two language tables; switching back needs no table
        let (en, enl) = s("en");
        let (de, del) = s("de");
        let (te, tel) = s("hello = Hello");
        let (td, tdl) = s("hello = Hallo");
        assert_eq!(rfSetLanguageText(ctx, en, enl, te, tel), RF_SUCCESS);
        assert_eq!(rfSetLanguageText(ctx, de, del, td, tdl), RF_SUCCESS);
        assert_eq!(rfUseLanguage(ctx, en, enl), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 600.0, 400.0), RF_SUCCESS);
        let (mut p, mut n) = (std::ptr::null(), 0usize);
        assert_eq!(rfGetText(ctx, node(ctx, "hello"), &mut p, &mut n), RF_SUCCESS);
        assert_eq!(text_of(p, n), "Hello");
        // the widgets' words follow the app's language: nothing to call
        assert_eq!(rfUseLanguage(ctx, de, del), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 600.0, 400.0), RF_SUCCESS);
        assert_eq!(rfGetText(ctx, node(ctx, "cancel"), &mut p, &mut n), RF_SUCCESS);
        assert_eq!(text_of(p, n), "Abbrechen");
        let (fr, frl) = s("fr");
        assert_eq!(rfUseLanguage(ctx, fr, frl), RF_ERROR_INVALID_ARGUMENT);
        rfDestroyContext(ctx);
    }
}

/// The computed value of a CSS property at the first node a selector finds.
unsafe fn computed(ctx: RfContext, selector: &str, property: &str) -> RfValue {
    let mut n: RfNode = 0;
    let (sp, sl) = s(selector);
    assert_eq!(unsafe { rfQuerySelector(ctx, 0, sp, sl, &mut n) }, RF_SUCCESS, "{selector}");
    let (pp, pl) = s(property);
    let mut v: RfValue = unsafe { std::mem::zeroed() };
    assert_eq!(unsafe { rfGetComputedValue(ctx, n, rfIntern(ctx, pp, pl), &mut v) }, RF_SUCCESS, "{selector} {property}: {}", last_error());
    v
}

unsafe fn pointer(ctx: RfContext, kind: RfInputType, x: f32, y: f32) {
    let mut e: RfInputEvent = unsafe { std::mem::zeroed() };
    e.sType = RF_STRUCTURE_TYPE_INPUT_EVENT;
    e.r#type = kind;
    e.x = x;
    e.y = y;
    assert_eq!(unsafe { rfInput(ctx, &e) }, RF_SUCCESS);
    assert_eq!(unsafe { rfUpdate(ctx, 600.0, 400.0) }, RF_SUCCESS);
}

unsafe fn center(ctx: RfContext, n: RfNode) -> (f32, f32) {
    let mut b: RfNodeBox = unsafe { std::mem::zeroed() };
    b.sType = RF_STRUCTURE_TYPE_NODE_BOX;
    assert_eq!(unsafe { rfGetNodeBox(ctx, n, &mut b) }, RF_SUCCESS);
    (b.screenBox.x + b.screenBox.width / 2.0, b.screenBox.y + b.screenBox.height / 2.0)
}

/// rfEnableWidgets gives C apps the look Rust apps have: the default skin
/// with its theme colors and the dock's tabs and drag preview. The skin
/// and its light side can be changed.
#[test]
fn widgets_from_c_have_the_skin_and_the_dock_drag_preview() {
    unsafe {
        let markup = r#"<box style="width: 600; height: 400; flex-direction: column">
            <button id="ok"><text>OK</text></button>
            <dock id="dock" style="flex-grow: 1">
              <dock-split axis="row">
                <dock-area id="left" size="200"><dock-panel id="outliner" title="Outliner"/></dock-area>
                <dock-area id="main"><dock-panel id="view" title="View"/><dock-panel id="log" title="Log"/></dock-area>
              </dock-split>
            </dock>
          </box>"#;
        let (ctx, _) = setup(markup);
        let dock = node(ctx, "dock");
        assert_eq!(rfDockAttach(ctx, dock), RF_SUCCESS, "{}", last_error());
        assert_eq!(rfUpdate(ctx, 600.0, 400.0), RF_SUCCESS);
        // the skin's dark colors and the dock's tab strip
        assert_eq!(computed(ctx, "dock-tabs", "background-color").integer as u32, 0xFF2F_3238, "the default skin styles the dock tabs");
        assert_eq!(computed(ctx, "dock-tabs", "height").number[0], 22.0);
        assert_eq!(computed(ctx, "#ok", "border-radius").number[0], 4.0, "the default skin styles buttons");

        // dragging a tab shows where it would land
        let mut tab: RfNode = 0;
        let (sel, sell) = s("dock-tab");
        assert_eq!(rfQuerySelector(ctx, node(ctx, "main"), sel, sell, &mut tab), RF_SUCCESS);
        let (tx, ty) = center(ctx, tab);
        let (lx, ly) = center(ctx, node(ctx, "left"));
        pointer(ctx, RF_INPUT_POINTER_MOVE, tx, ty);
        pointer(ctx, RF_INPUT_POINTER_DOWN, tx, ty);
        for i in 1..=10 {
            let t = i as f32 / 10.0;
            pointer(ctx, RF_INPUT_POINTER_MOVE, tx + (lx - tx) * t, ty + (ly - ty) * t);
        }
        let mut drop: RfNode = 0;
        let (d, dl) = s(".dock-drop");
        assert_eq!(rfQuerySelector(ctx, 0, d, dl, &mut drop), RF_SUCCESS, "a drop marker while a tab is dragged");
        let mut b: RfNodeBox = std::mem::zeroed();
        b.sType = RF_STRUCTURE_TYPE_NODE_BOX;
        assert_eq!(rfGetNodeBox(ctx, drop, &mut b), RF_SUCCESS, "the marker is laid out (shown)");
        assert!(b.screenBox.width > 10.0 && b.screenBox.height > 10.0, "the marker covers the target: {:?}", (b.screenBox.width, b.screenBox.height));
        let fill = computed(ctx, ".dock-drop", "background-color").integer as u32;
        assert!(fill >> 24 != 0, "the marker is visible (skin color {fill:08x})");
        pointer(ctx, RF_INPUT_POINTER_UP, lx, ly);
        assert!(layout(ctx, dock).contains("outliner,view") || layout(ctx, dock).contains("view,outliner") || layout(ctx, dock).contains("[view]"), "the tab moved: {}", layout(ctx, dock));

        // another skin, and the light side
        assert_eq!(rfSetSkin(ctx, RF_SKIN_MONO), RF_SUCCESS, "{}", last_error());
        assert_eq!(rfUpdate(ctx, 600.0, 400.0), RF_SUCCESS);
        assert_eq!(computed(ctx, "#ok", "border-radius").number[0], 0.0, "Mono: square corners");
        assert_eq!(rfSetSkin(ctx, RF_SKIN_DEFAULT), RF_SUCCESS);
        assert_eq!(rfSetSkinScheme(ctx, RF_SKIN_SCHEME_LIGHT), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 600.0, 400.0), RF_SUCCESS);
        assert_eq!(computed(ctx, "dock-tabs", "background-color").integer as u32, 0xFFDF_E2E8, "the light side");
        let (bad, badl) = s("button { color: }}}");
        assert_eq!(rfSetSkinCss(ctx, bad, badl), RF_ERROR_PARSE);
        assert_eq!(computed(ctx, "dock-tabs", "background-color").integer as u32, 0xFFDF_E2E8, "a bad sheet changes nothing");
        // a setting of a skin: the glass of Liquid Glass, tinted
        assert_eq!(rfSetSkin(ctx, RF_SKIN_LIQUID_GLASS), RF_SUCCESS);
        assert_eq!(rfSetSkinSetting(ctx, RF_SKIN_SETTING_GLASS_CLARITY, 0.0), RF_SUCCESS, "{}", last_error());
        assert_eq!(rfSetSkinSetting(ctx, RF_SKIN_SETTING_GLASS_CLARITY, f32::NAN), RF_ERROR_INVALID_ARGUMENT);
        assert_eq!(rfSetSkinSetting(ctx, 99, 0.5), RF_ERROR_INVALID_ARGUMENT);
        rfDestroyContext(ctx);
    }
}

#[test]
fn a_drawer_opens_and_closes_from_c() {
    unsafe {
        let markup = r#"<box id="root" style="width: 600; height: 400">
            <drawer id="nav" modal title="Navigation" on-open="nav" on-close="nav" style="width: 200"><button id="home"/></drawer>
            <text id="hello">-</text>
          </box>"#;
        let (ctx, _) = setup(markup);
        let nav = node(ctx, "nav");
        let actions = |ctx| {
            let mut a: RfAction = std::mem::zeroed();
            let mut out = Vec::new();
            while rfNextAction(ctx, &mut a) == RF_SUCCESS {
                out.push((text_of(a.name, a.nameLength), text_of(a.eventName, a.eventNameLength)));
            }
            out
        };
        assert_eq!(rfSetDrawerOpen(ctx, nav, 1), RF_SUCCESS, "{}", last_error());
        assert_eq!(rfUpdate(ctx, 600.0, 400.0), RF_SUCCESS);
        assert_eq!(actions(ctx), [("nav".to_string(), "open".to_string())]);
        assert_eq!(rfSetDrawerOpen(ctx, nav, 0), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 600.0, 400.0), RF_SUCCESS);
        assert_eq!(actions(ctx), [("nav".to_string(), "close".to_string())]);
        assert_eq!(rfSetDrawerOpen(ctx, node(ctx, "hello"), 1), RF_ERROR_INVALID_ARGUMENT, "not a drawer");
        assert_eq!(rfSetDrawerOpen(ctx, 0xDEAD_BEEF, 1), RF_ERROR_INVALID_HANDLE);
        rfDestroyContext(ctx);
    }
}
