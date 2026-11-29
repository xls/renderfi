//! The mechanisms for plugins from C: owners (what a plugin registered goes
//! away with it), hot reload by mark and sweep, failed widgets and time
//! budgets as diagnostics, timers as actions, and the event name of actions.
#![allow(non_snake_case)]

use renderfi_c::generated::*;
use renderfi_c::*;
use std::ffi::{c_char, c_void};

fn s(text: &str) -> (*const c_char, usize) {
    (text.as_ptr() as *const c_char, text.len())
}

/// A node of the type `name` (rfCreateNode with only the type).
unsafe fn make_node(ctx: RfContext, name: &str, pNode: *mut RfNode) -> RfResult {
    let mut ci: RfNodeCreateInfo = unsafe { std::mem::zeroed() };
    (ci.sType, ci.typeName, ci.typeNameLength) = (RF_STRUCTURE_TYPE_NODE_CREATE_INFO, name.as_ptr() as *const std::ffi::c_char, name.len());
    unsafe { rfCreateNode(ctx, &ci, pNode) }
}

unsafe fn context() -> RfContext {
    let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 1 };
    let mut ctx: RfContext = std::ptr::null_mut();
    assert_eq!(unsafe { rfCreateContext(&ci, &mut ctx) }, RF_SUCCESS);
    ctx
}

unsafe fn node(ctx: RfContext, id: &str) -> Option<RfNode> {
    let mut n: RfNode = 0;
    let (p, l) = s(id);
    (unsafe { rfGetNodeById(ctx, p, l, &mut n) } == RF_SUCCESS).then_some(n)
}

/// A frame: update, then paint the tree (into a render target, so that
/// native widgets paint without a window or a file).
unsafe fn frame(ctx: RfContext, root: RfNode) {
    assert_eq!(unsafe { rfUpdate(ctx, 300.0, 200.0) }, RF_SUCCESS);
    let (n, l) = s("frame");
    assert_eq!(unsafe { rfCreateTarget(ctx, n, l, 300, 200) }, RF_SUCCESS);
    assert_eq!(unsafe { rfRenderNodeToTarget(ctx, n, l, root, 1.0, 0) }, RF_SUCCESS);
}

/// All diagnostics waiting, as (severity, message).
unsafe fn diagnostics(ctx: RfContext) -> Vec<(RfSeverity, String)> {
    let mut out = Vec::new();
    let mut d: RfDiagnostic = unsafe { std::mem::zeroed() };
    while unsafe { rfNextDiagnostic(ctx, &mut d) } == RF_SUCCESS {
        let text = unsafe { std::slice::from_raw_parts(d.message as *const u8, d.messageLength) };
        out.push((d.severity, String::from_utf8_lossy(text).into_owned()));
    }
    out
}

/// What the test widget's callbacks count.
#[derive(Default)]
struct Counts {
    paints: u32,
    destroyed: u32,
    /// Paint fails while this is set.
    fail: bool,
    /// Paint sleeps this long.
    sleep_ms: u64,
}

unsafe extern "C" fn paint(instance: *mut c_void, widget: RfWidget, _painter: RfPainter) {
    let c = unsafe { &mut *(instance as *mut Counts) };
    c.paints += 1;
    std::thread::sleep(std::time::Duration::from_millis(c.sleep_ms));
    if c.fail {
        let (p, l) = s("script error at plugin.as:12");
        assert_eq!(unsafe { rfWidgetFail(widget, p, l) }, RF_SUCCESS);
    }
}

unsafe extern "C" fn destroy(_user: *mut c_void, instance: *mut c_void) {
    unsafe { (*(instance as *mut Counts)).destroyed += 1 };
}

/// Register the native widget type `name` (instances share `counts`).
unsafe fn register(ctx: RfContext, name: &str, counts: &mut Counts) -> RfTypeId {
    let native = RfNativeWidgetInfo {
        sType: RF_STRUCTURE_TYPE_NATIVE_WIDGET_INFO,
        pNext: std::ptr::null(),
        userData: counts as *mut Counts as *mut c_void,
        create: None,
        destroy: Some(destroy),
        measure: None,
        paint: Some(paint),
        event: None,
        cursor: None,
        propsChanged: None,
        access: None,
        layout: None,
        takesText: 0,
    };
    let mut info: RfTypeCreateInfo = unsafe { std::mem::zeroed() };
    info.sType = RF_STRUCTURE_TYPE_TYPE_CREATE_INFO;
    info.pNext = &native as *const RfNativeWidgetInfo as *const c_void;
    (info.name, info.nameLength) = s(name);
    (info.base, info.baseLength) = s("box");
    let mut ty = 0;
    assert_eq!(unsafe { rfRegisterType(ctx, &info, &mut ty) }, RF_SUCCESS);
    ty
}

#[test]
fn an_owner_takes_what_it_registered_with_it() {
    unsafe {
        let ctx = context();
        let markup = r#"<box id="root" style="width: 300; height: 200"><box id="app-box"/></box>"#;
        let mut root = 0;
        assert_eq!(rfLoadMarkup(ctx, markup.as_ptr() as *const c_char, markup.len(), &mut root), RF_SUCCESS);
        assert_eq!(rfSetRoot(ctx, root), RF_SUCCESS);

        let mut plugin: RfOwner = 0;
        let (p, l) = s("terrain-tools");
        assert_eq!(rfCreateOwner(ctx, p, l, &mut plugin), RF_SUCCESS);
        let mut previous = 99;
        assert_eq!(rfSetCurrentOwner(ctx, plugin, &mut previous), RF_SUCCESS);
        assert_eq!(previous, 0, "the app was current");

        // the plugin's registrations: a type with a node, a panel from markup, a sheet, a timer
        let mut counts = Counts::default();
        register(ctx, "terrain-view", &mut counts);
        let panel_markup = r#"<box id="panel"><terrain-view id="view" style="width: 50; height: 50"/></box>"#;
        let mut panel = 0;
        assert_eq!(rfLoadMarkup(ctx, panel_markup.as_ptr() as *const c_char, panel_markup.len(), &mut panel), RF_SUCCESS);
        assert_eq!(rfAppendChild(ctx, root, panel), RF_SUCCESS);
        let (n, nl) = s("terrain");
        let css = "#panel { padding: 3 }";
        assert_eq!(rfSetStylesheet(ctx, n, nl, css.as_ptr() as *const c_char, css.len()), RF_SUCCESS);
        let (t, tl) = s("terrain.autosave");
        assert_eq!(rfSetTimer(ctx, t, tl, 60_000, 1), RF_SUCCESS);
        assert_eq!(rfSetCurrentOwner(ctx, 0, std::ptr::null_mut()), RF_SUCCESS);

        // an app node made with the type of the plugin
        let mut ty = 0;
        let (tn, tnl) = s("terrain-view");
        assert_eq!(rfFindType(ctx, rfIntern(ctx, tn, tnl), &mut ty), RF_SUCCESS);
        let mut app_view = 0;
        assert_eq!(make_node(ctx, "terrain-view", &mut app_view), RF_SUCCESS);
        assert_eq!(rfAppendChild(ctx, root, app_view), RF_SUCCESS);
        frame(ctx, root);
        assert!(counts.paints >= 1);
        assert!(node(ctx, "view").is_some());

        assert_eq!(rfDestroyOwner(ctx, plugin), RF_SUCCESS);
        frame(ctx, root);
        assert!(node(ctx, "panel").is_none(), "the plugin's panel is gone");
        assert!(node(ctx, "app-box").is_some(), "the app's nodes stay");
        let mut parent = 0;
        assert_eq!(rfGetParent(ctx, app_view, &mut parent), RF_ERROR_INVALID_HANDLE, "nodes of the plugin's types are gone too");
        assert_eq!(counts.destroyed, 2);
        assert_eq!(rfCancelTimer(ctx, t, tl), RF_EMPTY, "its timer is gone");
        assert_eq!(rfDestroyOwner(ctx, plugin), RF_ERROR_INVALID_HANDLE, "the handle is dead");
        assert_eq!(rfSetCurrentOwner(ctx, plugin, std::ptr::null_mut()), RF_ERROR_INVALID_HANDLE);
        // the type is still known, but new nodes of it get no callbacks
        let paints = counts.paints;
        let mut late = 0;
        assert_eq!(make_node(ctx, "terrain-view", &mut late), RF_SUCCESS);
        assert_eq!(rfAppendChild(ctx, root, late), RF_SUCCESS);
        frame(ctx, root);
        assert_eq!(counts.paints, paints);
        rfDestroyContext(ctx);
    }
}

#[test]
fn hot_reload_keeps_what_is_registered_again() {
    unsafe {
        let ctx = context();
        let markup = r#"<box style="width: 300; height: 200"/>"#;
        let mut root = 0;
        assert_eq!(rfLoadMarkup(ctx, markup.as_ptr() as *const c_char, markup.len(), &mut root), RF_SUCCESS);
        assert_eq!(rfSetRoot(ctx, root), RF_SUCCESS);
        let mut plugin: RfOwner = 0;
        let (p, l) = s("p");
        assert_eq!(rfCreateOwner(ctx, p, l, &mut plugin), RF_SUCCESS);
        assert_eq!(rfSetCurrentOwner(ctx, plugin, std::ptr::null_mut()), RF_SUCCESS);
        let mut counts = Counts { fail: true, ..Default::default() };
        let ty = register(ctx, "gauge", &mut counts);
        let mut gauge = 0;
        assert_eq!(make_node(ctx, "gauge", &mut gauge), RF_SUCCESS);
        assert_eq!(rfSetProperty(ctx, gauge, rfIntern(ctx, "width".as_ptr() as *const c_char, 5), &RfValue { r#type: RF_VALUE_TYPE_FLOAT, unit: 0, integer: 0, number: [40.0, 0.0, 0.0, 0.0], string: std::ptr::null(), stringLength: 0 }), RF_SUCCESS);
        assert_eq!(rfSetProperty(ctx, gauge, rfIntern(ctx, "height".as_ptr() as *const c_char, 6), &RfValue { r#type: RF_VALUE_TYPE_FLOAT, unit: 0, integer: 0, number: [40.0, 0.0, 0.0, 0.0], string: std::ptr::null(), stringLength: 0 }), RF_SUCCESS);
        assert_eq!(rfAppendChild(ctx, root, gauge), RF_SUCCESS);
        let (a, al) = s("old");
        let css = "box { opacity: 1 }";
        assert_eq!(rfSetStylesheet(ctx, a, al, css.as_ptr() as *const c_char, css.len()), RF_SUCCESS);
        assert_eq!(rfSetCurrentOwner(ctx, 0, std::ptr::null_mut()), RF_SUCCESS);

        // the paint fails: one error diagnostic, then no more callbacks
        frame(ctx, root);

        let d = diagnostics(ctx);
        assert_eq!(counts.paints, 1);
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].0, RF_SEVERITY_ERROR);
        assert!(d[0].1.contains("[p]") && d[0].1.contains("<gauge> paint failed: script error at plugin.as:12"), "{}", d[0].1);
        let mut x: RfDiagnostic = std::mem::zeroed();
        assert_eq!(rfNextDiagnostic(ctx, &mut x), RF_EMPTY);

        // reload: the type is registered again (same id, the node keeps its
        // instance and gets the new callbacks); the old sheet is not
        counts.fail = false;
        assert_eq!(rfBeginOwnerReload(ctx, plugin), RF_SUCCESS);
        assert_eq!(register(ctx, "gauge", &mut counts), ty);
        assert_eq!(rfEndOwnerReload(ctx, plugin), RF_SUCCESS);
        let mut parent = 0;
        assert_eq!(rfGetParent(ctx, gauge, &mut parent), RF_SUCCESS, "nodes are kept");
        assert_eq!(rfSetProperty(ctx, gauge, rfIntern(ctx, "width".as_ptr() as *const c_char, 5), &RfValue { r#type: RF_VALUE_TYPE_FLOAT, unit: 0, integer: 0, number: [41.0, 0.0, 0.0, 0.0], string: std::ptr::null(), stringLength: 0 }), RF_SUCCESS);
        frame(ctx, root);
        assert!(counts.paints >= 2, "the failed widget got another try");
        assert_eq!(counts.destroyed, 0);


        // a time budget: a slow paint is a warning, and it still draws
        assert_eq!(rfSetOwnerBudget(ctx, plugin, 1000), RF_SUCCESS);
        counts.sleep_ms = 5;
        assert_eq!(rfSetProperty(ctx, gauge, rfIntern(ctx, "width".as_ptr() as *const c_char, 5), &RfValue { r#type: RF_VALUE_TYPE_FLOAT, unit: 0, integer: 0, number: [42.0, 0.0, 0.0, 0.0], string: std::ptr::null(), stringLength: 0 }), RF_SUCCESS);
        frame(ctx, root);
        let d = diagnostics(ctx);
        assert!(d.iter().any(|(sev, m)| *sev == RF_SEVERITY_WARNING && m.contains("<gauge> paint took") && m.contains("budget 1000 us")), "{d:?}");

        // a host reports its own error
        let (m, ml) = s("plugin.as:3: unknown function 'foo'");
        let mine = RfDiagnostic { sType: RF_STRUCTURE_TYPE_DIAGNOSTIC, pNext: std::ptr::null(), severity: RF_SEVERITY_ERROR, owner: plugin, node: 0, r#type: 0, message: m, messageLength: ml };
        assert_eq!(rfReportDiagnostic(ctx, &mine), RF_SUCCESS);
        assert_eq!(diagnostics(ctx), [(RF_SEVERITY_ERROR, "[p] plugin.as:3: unknown function 'foo'".to_string())]);
        rfDestroyContext(ctx);
        assert_eq!(counts.destroyed, 1);
    }
}

#[test]
fn timers_come_as_actions_with_their_event_name() {
    unsafe {
        let ctx = context();
        let (t, tl) = s("tick");
        assert_eq!(rfSetTimer(ctx, t, tl, 1, 0), RF_SUCCESS);
        let (o, ol) = s("other");
        assert_eq!(rfSetTimer(ctx, o, ol, 1, 1), RF_SUCCESS);
        assert_eq!(rfCancelTimer(ctx, o, ol), RF_SUCCESS);
        std::thread::sleep(std::time::Duration::from_millis(10));
        assert_eq!(rfUpdate(ctx, 100.0, 100.0), RF_SUCCESS);
        let mut a: RfAction = std::mem::zeroed();
        assert_eq!(rfNextAction(ctx, &mut a), RF_SUCCESS);
        assert_eq!(a.event, RF_ACTION_TIMER);
        assert_eq!(std::slice::from_raw_parts(a.name as *const u8, a.nameLength), b"tick");
        assert_eq!(std::slice::from_raw_parts(a.eventName as *const u8, a.eventNameLength), b"timer");
        assert_eq!(rfNextAction(ctx, &mut a), RF_EMPTY, "a timer without repeat fires once; a cancelled one never");
        std::thread::sleep(std::time::Duration::from_millis(5));
        assert_eq!(rfUpdate(ctx, 100.0, 100.0), RF_SUCCESS);
        assert_eq!(rfNextAction(ctx, &mut a), RF_EMPTY);
        assert_eq!(rfCancelTimer(ctx, t, tl), RF_EMPTY);
        rfDestroyContext(ctx);
    }
}

#[test]
fn a_scene_in_a_target_without_a_gpu() {
    unsafe {
        let ctx = context();
        let markup = r#"<image id="view" src="view" style="width: 32; height: 32"/>"#;
        let mut root = 0;
        assert_eq!(rfLoadMarkup(ctx, markup.as_ptr() as *const c_char, markup.len(), &mut root), RF_SUCCESS);
        assert_eq!(rfSetRoot(ctx, root), RF_SUCCESS);
        let (n, nl) = s("view");
        // a triangle that covers the middle of the view
        let v = |x: f32, y: f32| RfMeshVertex { position: [x, y, 0.0], normal: [0.0, 0.0, 1.0], uv: [0.0, 0.0], color: 0 };
        let vertices = [v(-1.0, -1.0), v(3.0, -1.0), v(-1.0, 3.0)];
        let indices = [0u32, 1, 2];
        let (m, ml) = s("tri");
        assert_eq!(rfCreateMesh(ctx, m, ml, vertices.as_ptr(), 3, indices.as_ptr(), 3), RF_SUCCESS);
        assert_eq!(rfCreateMesh(ctx, m, ml, vertices.as_ptr(), 3, [7u32].as_ptr(), 1), RF_ERROR_INVALID_ARGUMENT, "an index out of range");
        let identity = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
        let scene = RfScene3d { sType: RF_STRUCTURE_TYPE_SCENE_3D, pNext: std::ptr::null(), clearColor: 0xFF000000, view: identity, projection: identity, light: [0.0, 0.0, -1.0], lightInView: 0, ambient: 0xFF404040, samples: 1 };
        let mut draw: RfDraw3d = std::mem::zeroed();
        draw.sType = RF_STRUCTURE_TYPE_DRAW_3D;
        (draw.mesh, draw.meshLength) = (m, ml);
        draw.model = identity;
        draw.color = 0xFF00FF00;
        assert_eq!(rfSetTargetScene(ctx, n, nl, &scene, &draw, 1), RF_ERROR_INVALID_ARGUMENT, "no target yet");
        assert_eq!(rfCreateTarget(ctx, n, nl, 8, 8), RF_SUCCESS);
        assert_eq!(rfSetTargetScene(ctx, n, nl, &scene, &draw, 1), RF_SUCCESS);
        // drawn again with the size it had (the CPU keeps it)
        assert_eq!(rfSetTargetScene(ctx, n, nl, &scene, &draw, 1), RF_SUCCESS);
        let mut bad = draw;
        let (x, xl) = s("nothing");
        (bad.mesh, bad.meshLength) = (x, xl);
        assert_eq!(rfSetTargetScene(ctx, n, nl, &scene, &bad, 1), RF_ERROR_INVALID_ARGUMENT);
        // without a GPU window an app renderer cannot run
        assert_eq!(rfSetTargetRenderer(ctx, n, nl, None, std::ptr::null_mut()), RF_ERROR_INVALID_ARGUMENT, "the target became pixels");
        let (g, gl) = s("gpu");
        assert_eq!(rfCreateTarget(ctx, g, gl, 8, 8), RF_SUCCESS);
        assert_eq!(rfSetTargetRenderer(ctx, g, gl, None, std::ptr::null_mut()), RF_ERROR_FEATURE_NOT_PRESENT);
        assert_eq!(rfMarkTargetDirty(ctx, g, gl), RF_SUCCESS);
        assert_eq!(rfDestroyMesh(ctx, m, ml), RF_SUCCESS);
        assert_eq!(rfDestroyMesh(ctx, m, ml), RF_EMPTY);
        assert_eq!(rfUpdate(ctx, 32.0, 32.0), RF_SUCCESS);
        rfDestroyContext(ctx);
    }
}
