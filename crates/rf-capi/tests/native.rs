//! A native widget through the C API: the callback table chained to
//! rfRegisterType, the rfWidget / rfPaint / rfAccess functions, events as
//! structs, emitted actions and the life of an instance.
#![allow(non_snake_case)]

use renderfi_c::generated::*;
use renderfi_c::*;
use std::ffi::{c_char, c_void};

/// What the callbacks write down (the "app" side of the test).
#[derive(Default)]
struct Log {
    lines: Vec<String>,
    live: i32,
    context: usize,
    value_atom: RfAtom,
    grab_atom: RfAtom,
}

/// One widget instance: a level meter.
struct Meter {
    log: *mut Log,
    value: f64,
}

fn s(text: &str) -> (*const c_char, usize) {
    (text.as_ptr() as *const c_char, text.len())
}

fn string_value(text: &str) -> RfValue {
    RfValue { r#type: RF_VALUE_TYPE_STRING, unit: 0, integer: 0, number: [0.0; 4], string: text.as_ptr() as *const c_char, stringLength: text.len() }
}

fn float_value(v: f64) -> RfValue {
    RfValue { r#type: RF_VALUE_TYPE_FLOAT, unit: 0, integer: 0, number: [v, 0.0, 0.0, 0.0], string: std::ptr::null(), stringLength: 0 }
}

unsafe fn log<'a>(m: *mut c_void) -> (&'a mut Meter, &'a mut Log) {
    let m = unsafe { &mut *(m as *mut Meter) };
    let l = unsafe { &mut *m.log };
    (m, l)
}

unsafe fn read_value(widget: RfWidget, atom: RfAtom) -> f64 {
    let mut v = float_value(0.0);
    assert_eq!(unsafe { rfWidgetGetProperty(widget, atom, &mut v) }, RF_SUCCESS);
    v.number[0]
}

unsafe extern "C" fn create(user: *mut c_void, widget: RfWidget) -> *mut c_void {
    let l = unsafe { &mut *(user as *mut Log) };
    l.live += 1;
    let value = unsafe { read_value(widget, l.value_atom) };
    l.lines.push(format!("create {value}"));
    Box::into_raw(Box::new(Meter { log: l, value })) as *mut c_void
}

unsafe extern "C" fn destroy(user: *mut c_void, instance: *mut c_void) {
    let l = unsafe { &mut *(user as *mut Log) };
    l.live -= 1;
    drop(unsafe { Box::from_raw(instance as *mut Meter) });
}

unsafe extern "C" fn measure(instance: *mut c_void, widget: RfWidget, aw: f32, _ah: f32, pw: *mut f32, ph: *mut f32) -> RfBool32 {
    let (_, l) = unsafe { log(instance) };
    let (text, n) = s("Level");
    let (mut tw, mut th) = (0.0, 0.0);
    assert_eq!(unsafe { rfWidgetMeasureText(widget, text, n, std::ptr::null(), 0.0, &mut tw, &mut th) }, RF_SUCCESS);
    assert!(tw > 20.0 && th > 10.0);
    l.lines.push(format!("measure {aw}"));
    unsafe {
        *pw = 200.0;
        *ph = 30.0;
    }
    1
}

unsafe extern "C" fn paint(instance: *mut c_void, widget: RfWidget, painter: RfPainter) {
    let (m, l) = unsafe { log(instance) };
    let mut st: RfWidgetState = unsafe { std::mem::zeroed() };
    assert_eq!(unsafe { rfWidgetGetState(widget, &mut st) }, RF_SUCCESS);
    l.lines.push(format!("paint {}x{} scale {}", st.width, st.height, st.pixelScale));
    // the app's context is in use during a callback
    let mut rect: RfRect = unsafe { std::mem::zeroed() };
    assert_eq!(unsafe { rfGetLayout(l.context as RfContext, st.node, &mut rect) }, RF_ERROR_BUSY);
    let back = RfRect { x: 0.0, y: 0.0, width: st.width, height: st.height };
    let bar = RfRect { x: 0.0, y: 0.0, width: st.width * m.value as f32, height: st.height };
    unsafe {
        assert_eq!(rfPaintGradient(painter, &back, 4.0, 0xFF30_3030, 0xFF20_2020), RF_SUCCESS);
        // the theme's accent color, with a fallback
        let (name, n) = s("--accent");
        let (mut v, mut vn) = (std::ptr::null(), 0usize);
        let accent = if rfWidgetGetVariable(widget, name, n, &mut v, &mut vn) == RF_SUCCESS { 0xFF00_FF00 } else { 0xFFFF_0000 };
        assert_eq!(rfPaintPushClip(painter, &back, 4.0), RF_SUCCESS);
        assert_eq!(rfPaintRect(painter, &bar, 0.0, accent), RF_SUCCESS);
        assert_eq!(rfPaintPopClip(painter), RF_SUCCESS);
        assert_eq!(rfPaintBorder(painter, &back, 4.0, 1.0, 0xFF80_8080), RF_SUCCESS);
        let style = RfTextStyle { sType: RF_STRUCTURE_TYPE_TEXT_STYLE, pNext: std::ptr::null(), color: 0xFFFF_FFFF, fontSize: st.fontSize, bold: 1, monospace: 0 };
        let (text, n) = s("Level");
        assert_eq!(rfPaintText(painter, text, n, &style, 6.0, 6.0), RF_SUCCESS);
        let m6 = [2.0f32, 0.0, 0.0, 2.0, 10.0, 0.0];
        assert_eq!(rfPaintPushTransform(painter, m6.as_ptr()), RF_SUCCESS);
        let line = [
            RfDrawCommand { verb: RF_DRAW_VERB_MOVE_TO, color: 0, v: [0.0, 0.0, 0.0, 0.0, 0.0, 0.0] },
            RfDrawCommand { verb: RF_DRAW_VERB_LINE_TO, color: 0, v: [10.0, 5.0, 0.0, 0.0, 0.0, 0.0] },
            RfDrawCommand { verb: RF_DRAW_VERB_STROKE, color: 0xFFFF_FFFF, v: [1.0, 0.0, 0.0, 0.0, 0.0, 0.0] },
        ];
        assert_eq!(rfPaintPath(painter, line.as_ptr(), line.len()), RF_SUCCESS);
        assert_eq!(rfPaintPopTransform(painter), RF_SUCCESS);
        let (img, n) = s("nope");
        assert_eq!(rfPaintImage(painter, img, n, &back), RF_EMPTY);
        // a handle of another kind is refused
        assert_eq!(rfPaintRect(widget as RfPainter, &back, 0.0, 0), RF_ERROR_INVALID_HANDLE);
    }
}

unsafe extern "C" fn event(instance: *mut c_void, widget: RfWidget, e: *const RfWidgetEvent) -> RfBool32 {
    let (m, l) = unsafe { log(instance) };
    let e = unsafe { &*e };
    match e.r#type {
        RF_WIDGET_EVENT_POINTER_DOWN | RF_WIDGET_EVENT_POINTER_MOVE if e.r#type == RF_WIDGET_EVENT_POINTER_DOWN || e.buttons & 1 != 0 => {
            // click or drag sets the level
            m.value = (e.x as f64 / 200.0).clamp(0.0, 1.0);
            l.lines.push(format!("set {} at {} {}", m.value, e.x, e.y));
            unsafe {
                assert_eq!(rfWidgetSetProperty(widget, l.value_atom, &float_value(m.value)), RF_SUCCESS);
                let (name, n) = s("meter.changed");
                let text = format!("{:.2}", m.value);
                assert_eq!(rfWidgetEmit(widget, name, n, &string_value(&text)), RF_SUCCESS);
                assert_eq!(rfWidgetRequestRepaint(widget), RF_SUCCESS);
                assert_eq!(rfWidgetFocus(widget), RF_SUCCESS);
            }
            1
        }
        RF_WIDGET_EVENT_POINTER_UP => {
            l.lines.push(format!("up {} {}", e.x, e.y));
            1
        }
        RF_WIDGET_EVENT_KEY_DOWN => {
            l.lines.push(format!("key {} {}", e.key, e.character));
            (e.key == RF_KEY_CHARACTER) as RfBool32
        }
        RF_WIDGET_EVENT_TEXT => {
            let t = unsafe { std::str::from_utf8_unchecked(std::slice::from_raw_parts(e.text as *const u8, e.textLength)) };
            l.lines.push(format!("text {t}"));
            1
        }
        RF_WIDGET_EVENT_FOCUS_IN => {
            l.lines.push("focus-in".into());
            0
        }
        RF_WIDGET_EVENT_ACCESS_ACTION => {
            let t = unsafe { std::str::from_utf8_unchecked(std::slice::from_raw_parts(e.text as *const u8, e.textLength)) };
            l.lines.push(format!("access {} {t}", e.accessId));
            1
        }
        _ => 0,
    }
}

unsafe extern "C" fn cursor(instance: *mut c_void, x: f32, _y: f32) -> RfAtom {
    let (_, l) = unsafe { log(instance) };
    if x < 100.0 { l.grab_atom } else { 0 }
}

unsafe extern "C" fn props_changed(instance: *mut c_void, widget: RfWidget, changed: *const RfAtom, count: u32) {
    let (m, l) = unsafe { log(instance) };
    let changed = unsafe { std::slice::from_raw_parts(changed, count as usize) };
    if changed.contains(&l.value_atom) {
        m.value = unsafe { read_value(widget, l.value_atom) };
        l.lines.push(format!("props value={}", m.value));
    }
}

unsafe extern "C" fn access(instance: *mut c_void, widget: RfWidget, builder: RfAccessBuilder) {
    let (m, _) = unsafe { log(instance) };
    unsafe {
        // reading is fine here, asking for changes is not
        assert_eq!(rfWidgetRequestRepaint(widget), RF_ERROR_INVALID_ARGUMENT);
        let (role, rn) = s("meter");
        let (name, nn) = s("Level");
        assert_eq!(rfAccessBegin(builder, 7, role, rn, name, nn, &RfRect { x: 0.0, y: 0.0, width: 200.0, height: 30.0 }), RF_SUCCESS);
        let v = format!("{:.0}%", m.value * 100.0);
        assert_eq!(rfAccessSetValue(builder, v.as_ptr() as *const c_char, v.len()), RF_SUCCESS);
        let (a, an) = s("increment");
        assert_eq!(rfAccessAddAction(builder, a, an), RF_SUCCESS);
        assert_eq!(rfAccessEnd(builder), RF_SUCCESS);
    }
}

unsafe fn atom(ctx: RfContext, name: &str) -> RfAtom {
    unsafe { rfIntern(ctx, name.as_ptr() as *const c_char, name.len()) }
}

unsafe fn input(ctx: RfContext, ty: RfInputType, x: f32, y: f32) {
    let mut e: RfInputEvent = unsafe { std::mem::zeroed() };
    e.sType = RF_STRUCTURE_TYPE_INPUT_EVENT;
    e.r#type = ty;
    e.x = x;
    e.y = y;
    assert_eq!(unsafe { rfInput(ctx, &e) }, RF_SUCCESS);
}

#[test]
fn a_c_widget_measures_paints_and_handles_input() {
    unsafe {
        let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 1 };
        let mut ctx: RfContext = std::ptr::null_mut();
        assert_eq!(rfCreateContext(&ci, &mut ctx), RF_SUCCESS);
        let mut l = Box::new(Log { context: ctx as usize, value_atom: atom(ctx, "value"), grab_atom: atom(ctx, "grab"), ..Default::default() });

        // the type: one new property, focusable, and the callback table in pNext
        let (pn, pnn) = s("value");
        let props = [RfPropertyDesc { sType: RF_STRUCTURE_TYPE_PROPERTY_DESC, pNext: std::ptr::null(), name: pn, nameLength: pnn, valueType: RF_VALUE_TYPE_FLOAT, flags: RF_PROPERTY_PAINT_BIT, defaultValue: float_value(0.25), keywords: std::ptr::null(), keywordsLength: 0, doc: std::ptr::null(), docLength: 0, category: std::ptr::null(), categoryLength: 0 }];
        let (fname, fnn) = s("focusable");
        let defaults = [RfField { name: fname, nameLength: fnn, value: string_value("true") }];
        let table = RfNativeWidgetInfo {
            sType: RF_STRUCTURE_TYPE_NATIVE_WIDGET_INFO,
            pNext: std::ptr::null(),
            userData: &mut *l as *mut Log as *mut c_void,
            create: Some(create),
            destroy: Some(destroy),
            measure: Some(measure),
            paint: Some(paint),
            event: Some(event),
            cursor: Some(cursor),
            propsChanged: Some(props_changed),
            access: Some(access),
            layout: None,
        };
        let (name, nn) = s("meter");
        let (base, bn) = s("box");
        let mut tci = RfTypeCreateInfo {
            sType: RF_STRUCTURE_TYPE_TYPE_CREATE_INFO,
            pNext: &table as *const RfNativeWidgetInfo as *const c_void,
            name,
            nameLength: nn,
            base,
            baseLength: bn,
            doc: std::ptr::null(),
            docLength: 0,
            pProperties: props.as_ptr(),
            propertyCount: 1,
            pDefaults: defaults.as_ptr(),
            defaultCount: 1,
            pEvents: std::ptr::null(),
            eventCount: 0,
        };
        let mut ty: RfTypeId = 0;
        assert_eq!(rfRegisterType(ctx, &tci, &mut ty), RF_SUCCESS);
        // a table without paint is refused
        let no_paint = RfNativeWidgetInfo { paint: None, ..table };
        let (name2, nn2) = s("meter2");
        tci.name = name2;
        tci.nameLength = nn2;
        tci.pNext = &no_paint as *const RfNativeWidgetInfo as *const c_void;
        assert_eq!(rfRegisterType(ctx, &tci, &mut ty), RF_ERROR_INVALID_ARGUMENT);

        let markup = r#"<box style="padding: 10; align-items: flex-start; flex-direction: column">
            <style> :root { --accent: #00ff00 } </style>
            <meter id="m" value="0.5"/></box>"#;
        let mut root: RfNode = 0;
        assert_eq!(rfLoadMarkup(ctx, markup.as_ptr() as *const c_char, markup.len(), &mut root), RF_SUCCESS);
        assert_eq!(rfSetRoot(ctx, root), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 400.0, 200.0), RF_SUCCESS);
        assert_eq!(l.live, 1);
        assert_eq!(l.lines[0], "create 0.5");
        assert!(l.lines.iter().any(|x| x.starts_with("measure")));

        // measured size; painted once for two renders
        let mut text = std::ptr::null();
        let mut len = 0usize;
        assert_eq!(rfDumpTree(ctx, &mut text, &mut len), RF_SUCCESS);
        let dump = std::str::from_utf8(std::slice::from_raw_parts(text as *const u8, len)).unwrap().to_string();
        assert!(dump.contains("meter #m [10 10 200x30]"), "{dump}");
        let dir = std::env::temp_dir().join("renderfi-capi-native-test.png");
        let path = dir.to_str().unwrap();
        let png = RfRenderToPngInfo { sType: RF_STRUCTURE_TYPE_RENDER_TO_PNG_INFO, pNext: std::ptr::null(), path: path.as_ptr() as *const c_char, pathLength: path.len(), width: 400, height: 200, scale: 1.0 };
        assert_eq!(rfRenderToPng(ctx, &png), RF_SUCCESS);
        assert_eq!(rfRenderToPng(ctx, &png), RF_SUCCESS);
        let _ = std::fs::remove_file(&dir);
        let paints = |l: &Log| l.lines.iter().filter(|x| x.starts_with("paint")).count();
        assert_eq!(paints(&l), 1, "{:?}", l.lines);
        assert!(l.lines.contains(&"paint 200x30 scale 1".to_string()));

        // accessibility: the widget's own node inside the node's group
        assert_eq!(rfDumpAccessibility(ctx, &mut text, &mut len), RF_SUCCESS);
        let dump = std::str::from_utf8(std::slice::from_raw_parts(text as *const u8, len)).unwrap().to_string();
        assert!(dump.contains("meter \"Level\" value=\"50%\" [10 10 200x30] (increment)"), "{dump}");

        // a press at local (150, 5): events are local, the action comes out
        l.lines.clear();
        input(ctx, RF_INPUT_POINTER_MOVE, 160.0, 15.0);
        input(ctx, RF_INPUT_POINTER_DOWN, 160.0, 15.0);
        assert_eq!(l.lines, ["focus-in", "set 0.75 at 150 5"]);
        // captured: a move outside the widget still arrives, with the button held
        input(ctx, RF_INPUT_POINTER_MOVE, 60.0, 150.0);
        assert_eq!(l.lines[2], "set 0.25 at 50 140");
        input(ctx, RF_INPUT_POINTER_UP, 60.0, 150.0);
        assert_eq!(l.lines[3], "up 50 140");
        let mut actions = Vec::new();
        let mut a: RfAction = std::mem::zeroed();
        while rfNextAction(ctx, &mut a) == RF_SUCCESS {
            if a.event == RF_ACTION_EMIT {
                let name = std::str::from_utf8(std::slice::from_raw_parts(a.name as *const u8, a.nameLength)).unwrap();
                assert_eq!(a.payload.r#type, RF_VALUE_TYPE_STRING);
                let payload = std::str::from_utf8(std::slice::from_raw_parts(a.payload.string as *const u8, a.payload.stringLength)).unwrap();
                actions.push(format!("{name} {payload}"));
            }
        }
        assert_eq!(actions, ["meter.changed 0.75", "meter.changed 0.25"]);
        // the property the widget set is on the node; one more paint
        assert_eq!(rfUpdate(ctx, 400.0, 200.0), RF_SUCCESS);
        let mut v = float_value(0.0);
        assert_eq!(rfRenderToPng(ctx, &png), RF_SUCCESS);
        let _ = std::fs::remove_file(&dir);
        assert_eq!(paints(&l), 1);

        // keys go to the focused widget; a property set by the app arrives
        l.lines.clear();
        let mut e: RfInputEvent = std::mem::zeroed();
    e.sType = RF_STRUCTURE_TYPE_INPUT_EVENT;
        e.r#type = RF_INPUT_KEY_DOWN;
        e.key = RF_KEY_CHARACTER;
        e.character = 'x' as u32;
        assert_eq!(rfInput(ctx, &e), RF_SUCCESS);
        e.r#type = RF_INPUT_TEXT;
        let (t, tn) = s("x");
        e.text = t;
        e.textLength = tn;
        assert_eq!(rfInput(ctx, &e), RF_SUCCESS);
        assert_eq!(l.lines, ["key 1 120", "text x"]);
        // find the meter node through its emitted action's node handle
        input(ctx, RF_INPUT_POINTER_DOWN, 60.0, 15.0);
        input(ctx, RF_INPUT_POINTER_UP, 60.0, 15.0);
        let mut meter: RfNode = 0;
        while rfNextAction(ctx, &mut a) == RF_SUCCESS {
            if a.event == RF_ACTION_EMIT {
                meter = a.node;
            }
        }
        assert_ne!(meter, 0);
        assert_eq!(rfGetProperty(ctx, meter, l.value_atom, &mut v), RF_SUCCESS);
        assert_eq!(v.number[0], 0.25);
        l.lines.clear();
        assert_eq!(rfSetProperty(ctx, meter, l.value_atom, &float_value(0.9)), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 400.0, 200.0), RF_SUCCESS);
        assert_eq!(l.lines, ["props value=0.9"]);

        // the instance goes with its node, the rest with the context
        assert_eq!(rfDestroyNode(ctx, meter), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 400.0, 200.0), RF_SUCCESS);
        assert_eq!(l.live, 0);
        let mut again: RfNode = 0;
        assert_eq!(rfCreateNode(ctx, atom(ctx, "meter"), &mut again), RF_SUCCESS);
        assert_eq!(rfAppendChild(ctx, root, again), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 400.0, 200.0), RF_SUCCESS);
        assert_eq!(l.live, 1);
        rfDestroyContext(ctx);
        assert_eq!(l.live, 0);
    }
}
