//! More of native widgets through the C API: a widget that places its
//! child nodes, text layout handles, the input method's caret area, and
//! types registered at runtime seen from another thread.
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

unsafe fn atom(ctx: RfContext, name: &str) -> RfAtom {
    unsafe { rfIntern(ctx, name.as_ptr() as *const c_char, name.len()) }
}

fn table(user: *mut c_void) -> RfNativeWidgetInfo {
    RfNativeWidgetInfo { sType: RF_STRUCTURE_TYPE_NATIVE_WIDGET_INFO, pNext: std::ptr::null(), userData: user, create: None, destroy: None, measure: None, paint: None, event: None, cursor: None, propsChanged: None, access: None, layout: None, takesText: 0 }
}

unsafe fn register(ctx: RfContext, name: &str, info: Option<&RfNativeWidgetInfo>, focusable: bool) -> RfResult {
    let (name, nn) = s(name);
    let (base, bn) = s("box");
    let (fname, fnn) = s("focusable");
    let text = "true";
    let defaults = [RfField { name: fname, nameLength: fnn, value: RfValue { r#type: RF_VALUE_TYPE_STRING, unit: 0, integer: 0, number: [0.0; 4], string: text.as_ptr() as *const c_char, stringLength: text.len() } }];
    let tci = RfTypeCreateInfo {
        sType: RF_STRUCTURE_TYPE_TYPE_CREATE_INFO,
        pNext: info.map_or(std::ptr::null(), |i| i as *const RfNativeWidgetInfo as *const c_void),
        name,
        nameLength: nn,
        base,
        baseLength: bn,
        doc: std::ptr::null(),
        docLength: 0,
        pProperties: std::ptr::null(),
        propertyCount: 0,
        pDefaults: defaults.as_ptr(),
        defaultCount: focusable as u32,
        pEvents: std::ptr::null(),
        eventCount: 0,
    };
    let mut ty: RfTypeId = 0;
    unsafe { rfRegisterType(ctx, &tci, &mut ty) }
}

unsafe fn load(ctx: RfContext, markup: &str) -> RfNode {
    let mut root: RfNode = 0;
    unsafe {
        assert_eq!(rfLoadMarkup(ctx, markup.as_ptr() as *const c_char, markup.len(), &mut root), RF_SUCCESS);
        assert_eq!(rfSetRoot(ctx, root), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 400.0, 300.0), RF_SUCCESS);
    }
    root
}

unsafe fn layout_of(ctx: RfContext, node: RfNode) -> (f32, f32, f32, f32) {
    let mut r: RfRect = unsafe { std::mem::zeroed() };
    assert_eq!(unsafe { rfGetLayout(ctx, node, &mut r) }, RF_SUCCESS);
    (r.x, r.y, r.width, r.height)
}

// ---- a stack: children under each other, as high as each wants ---------------

#[derive(Default)]
struct Stack {
    children: Vec<RfNode>,
    layouts: u32,
}

/// Walk the children: returns the height used; `place` gets each rectangle.
unsafe fn stack_flow(widget: RfWidget, width: f32, mut place: impl FnMut(u32, RfRect)) -> f32 {
    let mut count = 0u32;
    unsafe {
        assert_eq!(rfWidgetGetChildren(widget, &mut count, std::ptr::null_mut()), RF_SUCCESS);
        let mut nodes = vec![0 as RfNode; count as usize];
        assert_eq!(rfWidgetGetChildren(widget, &mut count, nodes.as_mut_ptr()), RF_SUCCESS);
        let mut y = 0.0;
        for (i, &node) in nodes.iter().enumerate() {
            let mut size = RfSize { width: 0.0, height: 0.0 };
            assert_eq!(rfWidgetMeasureChild(widget, node, width, f32::INFINITY, &mut size), RF_SUCCESS);
            place(i as u32, RfRect { x: 0.0, y, width, height: size.height });
            y += size.height;
        }
        y
    }
}

unsafe extern "C" fn stack_measure(_instance: *mut c_void, widget: RfWidget, aw: f32, _ah: f32, pw: *mut f32, ph: *mut f32) -> RfBool32 {
    let width = if aw.is_finite() { aw } else { 100.0 };
    unsafe {
        *pw = width;
        *ph = stack_flow(widget, width, |_, _| {});
    }
    1
}

unsafe extern "C" fn stack_layout(instance: *mut c_void, widget: RfWidget, width: f32, height: f32, children: RfChildren) {
    let st = unsafe { &mut *(instance as *mut Stack) };
    st.layouts += 1;
    unsafe {
        let mut count = 0u32;
        assert_eq!(rfChildrenGetCount(children, &mut count), RF_SUCCESS);
        st.children = (0..count)
            .map(|i| {
                let mut n: RfNode = 0;
                assert_eq!(rfChildrenGetNode(children, i, &mut n), RF_SUCCESS);
                n
            })
            .collect();
        // the same sizes by index
        let mut size = RfSize { width: 0.0, height: 0.0 };
        assert_eq!(rfChildrenMeasure(children, 0, width, f32::INFINITY, &mut size), RF_SUCCESS);
        assert_eq!(size.height, 30.0);
        let used = stack_flow(widget, width, |i, r| assert_eq!(rfChildrenPlace(children, i, &r), RF_SUCCESS));
        assert_eq!(used, height);
        // errors: a bad index, a handle of another kind
        assert_eq!(rfChildrenPlace(children, count, &RfRect { x: 0.0, y: 0.0, width: 1.0, height: 1.0 }), RF_ERROR_INVALID_ARGUMENT);
        assert_eq!(rfChildrenGetCount(widget as RfChildren, &mut count), RF_ERROR_INVALID_HANDLE);
    }
}

unsafe extern "C" fn no_paint(_instance: *mut c_void, _widget: RfWidget, _painter: RfPainter) {}

#[test]
fn a_c_widget_places_its_children() {
    unsafe {
        let ctx = context();
        let mut st = Box::new(Stack::default());
        let info = RfNativeWidgetInfo { measure: Some(stack_measure), paint: Some(no_paint), layout: Some(stack_layout), ..table(&mut *st as *mut Stack as *mut c_void) };
        assert_eq!(register(ctx, "stack", Some(&info), false), RF_SUCCESS);
        load(
            ctx,
            r#"<box style="padding: 10; align-items: flex-start; flex-direction: column">
                 <stack style="width: 120; padding: 4">
                   <box style="height: 30; width: 20"/>
                   <box style="height: 50; flex-direction: column"><box style="flex-grow: 1"/></box>
                 </stack>
               </box>"#,
        );
        assert_eq!(st.layouts, 1);
        assert_eq!(st.children.len(), 2);
        // the content box starts at (14, 14) and is 112 wide
        assert_eq!(layout_of(ctx, st.children[0]), (14.0, 14.0, 112.0, 30.0));
        assert_eq!(layout_of(ctx, st.children[1]), (14.0, 44.0, 112.0, 50.0));
        // unchanged: not laid out again
        assert_eq!(rfUpdate(ctx, 400.0, 300.0), RF_SUCCESS);
        assert_eq!(st.layouts, 1);
        rfDestroyContext(ctx);
    }
}

// ---- text layouts and the caret area -------------------------------------------

#[derive(Default)]
struct Editor {
    painted: bool,
    caret: (f32, f32, f32, f32),
}

unsafe extern "C" fn editor_paint(instance: *mut c_void, widget: RfWidget, painter: RfPainter) {
    let ed = unsafe { &mut *(instance as *mut Editor) };
    unsafe {
        let (text, n) = s("hello world\nnext");
        let mut one: RfTextLayout = std::ptr::null_mut();
        assert_eq!(rfWidgetLayoutText(widget, text, 11, std::ptr::null(), 0.0, &mut one), RF_SUCCESS);
        let mut m: RfTextMetrics = std::mem::zeroed();
        assert_eq!(rfTextLayoutGetMetrics(one, &mut m), RF_SUCCESS);
        assert_eq!((m.lineCount, m.textLength), (1, 11));
        // the same numbers as rfWidgetMeasureText
        let (mut w, mut h) = (0.0, 0.0);
        assert_eq!(rfWidgetMeasureText(widget, text, 11, std::ptr::null(), 0.0, &mut w, &mut h), RF_SUCCESS);
        assert_eq!((m.width, m.height), (w, h));
        let mut c2: RfRect = std::mem::zeroed();
        let mut c7: RfRect = std::mem::zeroed();
        assert_eq!(rfTextLayoutGetCaret(one, 2, &mut c2), RF_SUCCESS);
        assert_eq!(rfTextLayoutGetCaret(one, 7, &mut c7), RF_SUCCESS);
        assert!(c2.x > 0.0 && c7.x > c2.x && c2.height == h && c2.width == 0.0);
        let mut at = 0usize;
        assert_eq!(rfTextLayoutHitTest(one, c7.x + 0.5, 2.0, &mut at), RF_SUCCESS);
        assert_eq!(at, 7);

        // wrapped at the caret of byte 7: "hello ", "world", "next"
        let style = RfTextStyle { sType: RF_STRUCTURE_TYPE_TEXT_STYLE, pNext: std::ptr::null(), color: 0xFFFF_FFFF, fontSize: 0.0, bold: 0, monospace: 0 };
        let mut two: RfTextLayout = std::ptr::null_mut();
        assert_eq!(rfWidgetLayoutText(widget, text, n, &style, c7.x, &mut two), RF_SUCCESS);
        assert_eq!(rfTextLayoutGetMetrics(two, &mut m), RF_SUCCESS);
        assert_eq!((m.lineCount, m.textLength), (3, 16));
        let mut line: RfTextLine = std::mem::zeroed();
        assert_eq!(rfTextLayoutGetLine(two, 1, &mut line), RF_SUCCESS);
        assert_eq!((line.start, line.end), (6, 11));
        assert!(line.top > 0.0 && line.baseline > line.top && line.baseline < line.top + line.height);
        assert_eq!(rfTextLayoutGetLine(two, 3, &mut line), RF_ERROR_INVALID_ARGUMENT);
        // a selection over all three lines: the count, then the rectangles
        let mut count = 0u32;
        assert_eq!(rfTextLayoutGetSelectionRects(two, 1, 14, &mut count, std::ptr::null_mut()), RF_SUCCESS);
        assert_eq!(count, 3);
        let mut rects = [RfRect { x: 0.0, y: 0.0, width: 0.0, height: 0.0 }; 3];
        count = 2;
        assert_eq!(rfTextLayoutGetSelectionRects(two, 1, 14, &mut count, rects.as_mut_ptr()), RF_INCOMPLETE);
        count = 3;
        assert_eq!(rfTextLayoutGetSelectionRects(two, 1, 14, &mut count, rects.as_mut_ptr()), RF_SUCCESS);
        assert!(rects[0].x > 0.0 && rects[1].x == 0.0 && rects[1].y == line_top(two, 1) && rects[2].width > 0.0);
        // paint the selection and the text; the first layout is still valid
        for r in &rects {
            assert_eq!(rfPaintRect(painter, r, 0.0, 0x804A_8CFF), RF_SUCCESS);
        }
        assert_eq!(rfPaintTextLayout(painter, two, 0.0, 0.0, 0xFFFF_FFFF), RF_SUCCESS);
        assert_eq!(rfPaintTextLayout(painter, one, 0.0, 60.0, 0xFFFF_FFFF), RF_SUCCESS);
        // handles of another kind are refused
        assert_eq!(rfTextLayoutGetMetrics(widget as RfTextLayout, &mut m), RF_ERROR_INVALID_HANDLE);
        assert_eq!(rfPaintTextLayout(painter, painter as RfTextLayout, 0.0, 0.0, 0), RF_ERROR_INVALID_HANDLE);
        ed.caret = (c7.x, c7.y, 2.0, c7.height);
    }
    ed.painted = true;
}

unsafe fn line_top(layout: RfTextLayout, index: u32) -> f32 {
    let mut line: RfTextLine = unsafe { std::mem::zeroed() };
    assert_eq!(unsafe { rfTextLayoutGetLine(layout, index, &mut line) }, RF_SUCCESS);
    line.top
}

unsafe extern "C" fn editor_event(instance: *mut c_void, widget: RfWidget, e: *const RfWidgetEvent) -> RfBool32 {
    let ed = unsafe { &mut *(instance as *mut Editor) };
    let e = unsafe { &*e };
    unsafe {
        match e.r#type {
            RF_WIDGET_EVENT_FOCUS_IN => {
                let (x, y, width, height) = ed.caret;
                assert_eq!(rfWidgetSetImeArea(widget, &RfRect { x, y, width, height }), RF_SUCCESS);
            }
            RF_WIDGET_EVENT_TEXT => assert_eq!(rfWidgetSetImeArea(widget, std::ptr::null()), RF_SUCCESS),
            _ => {}
        }
    }
    0
}

#[test]
fn text_layout_handles_and_the_ime_area() {
    unsafe {
        let ctx = context();
        let mut ed = Box::new(Editor::default());
        let info = RfNativeWidgetInfo { paint: Some(editor_paint), event: Some(editor_event), ..table(&mut *ed as *mut Editor as *mut c_void) };
        assert_eq!(register(ctx, "editor", Some(&info), true), RF_SUCCESS);
        load(ctx, r#"<box style="padding: 10; align-items: flex-start"><editor style="width: 200; height: 100; padding: 5"/></box>"#);
        let dir = std::env::temp_dir().join("renderfi-capi-text-layout-test.png");
        let path = dir.to_str().unwrap();
        let png = RfRenderToImageInfo { sType: RF_STRUCTURE_TYPE_RENDER_TO_IMAGE_INFO, path: path.as_ptr() as *const c_char, pathLength: path.len(), width: 400, height: 300, ..std::mem::zeroed() };
        assert_eq!(rfRenderToImage(ctx, &png, std::ptr::null_mut(), std::ptr::null_mut()), RF_SUCCESS);
        let _ = std::fs::remove_file(&dir);
        assert!(ed.painted);

        // no area before the widget has the focus and gives one
        let mut area: RfRect = std::mem::zeroed();
        assert_eq!(rfGetImeArea(ctx, &mut area), RF_EMPTY);
        let mut e: RfInputEvent = std::mem::zeroed();
    e.sType = RF_STRUCTURE_TYPE_INPUT_EVENT;
        for ty in [RF_INPUT_POINTER_MOVE, RF_INPUT_POINTER_DOWN, RF_INPUT_POINTER_UP] {
            e.r#type = ty;
            (e.x, e.y) = (50.0, 50.0);
            assert_eq!(rfInput(ctx, &e), RF_SUCCESS);
        }
        // the content box starts at (15, 15)
        assert_eq!(rfGetImeArea(ctx, &mut area), RF_SUCCESS);
        assert_eq!((area.x, area.y, area.width, area.height), (15.0 + ed.caret.0, 15.0 + ed.caret.1, 2.0, ed.caret.3));
        // text makes this widget clear it
        e.r#type = RF_INPUT_TEXT;
        let (t, n) = s("x");
        (e.text, e.textLength) = (t, n);
        assert_eq!(rfInput(ctx, &e), RF_SUCCESS);
        assert_eq!(rfGetImeArea(ctx, &mut area), RF_EMPTY);
        rfDestroyContext(ctx);
    }
}

// ---- types registered at runtime, from another thread -------------------------

#[test]
fn a_worker_creates_nodes_of_types_registered_at_runtime() {
    unsafe {
        let ctx = context();
        let root = load(ctx, r#"<box style="flex-direction: column"/>"#);
        let before = {
            let mut n = 0u32;
            assert_eq!(rfEnumerateTypes(ctx, &mut n, std::ptr::null_mut()), RF_SUCCESS);
            n
        };
        assert_eq!(register(ctx, "gadget", None, false), RF_SUCCESS);
        let gadget = atom(ctx, "gadget");
        let c = ctx as usize;
        let made = std::thread::spawn(move || {
            let ctx = c as RfContext;
            // reflection sees the new type on this thread too
            let mut ty: RfTypeId = 0;
            assert_eq!(rfFindType(ctx, gadget, &mut ty), RF_SUCCESS);
            let mut n = 0u32;
            assert_eq!(rfEnumerateTypes(ctx, &mut n, std::ptr::null_mut()), RF_SUCCESS);
            assert_eq!(n, before + 1);
            let mut info: RfTypeInfo = std::mem::zeroed();
            assert_eq!(rfGetTypeInfo(ctx, ty, &mut info), RF_SUCCESS);
            assert_eq!(info.name, gadget);
            let mut prop: RfPropertyInfo = std::mem::zeroed();
            assert_eq!(rfGetPropertyInfo(ctx, ty, 0, &mut prop), RF_SUCCESS);
            // a node of it: the handle is valid at once, the node at the next update
            let mut node: RfNode = 0;
            assert_eq!(make_node(ctx, "gadget", &mut node), RF_QUEUED);
            assert_eq!(rfAppendChild(ctx, root, node), RF_QUEUED);
            // not registered yet; registering is for the owner thread
            let mut none: RfNode = 0;
            assert_eq!(make_node(ctx, "later", &mut none), RF_ERROR_UNKNOWN_TYPE);
            assert_eq!(register(ctx, "later", None, false), RF_ERROR_WRONG_THREAD);
            node
        })
        .join()
        .unwrap();
        assert_eq!(rfUpdate(ctx, 400.0, 300.0), RF_SUCCESS);
        let mut text = std::ptr::null();
        let mut len = 0usize;
        assert_eq!(rfDumpTree(ctx, &mut text, &mut len), RF_SUCCESS);
        let dump = std::str::from_utf8(std::slice::from_raw_parts(text.cast::<u8>(), len)).unwrap();
        assert!(dump.contains("gadget"), "{dump}");
        assert_eq!(layout_of(ctx, made).2, 400.0);
        rfDestroyContext(ctx);
    }
}

// ---- children placed with a transform ----------------------------------------------

unsafe extern "C" fn shift_layout(_instance: *mut c_void, _widget: RfWidget, _width: f32, _height: f32, children: RfChildren) {
    unsafe {
        // the child, moved 100 to the right and half as strong, with an eye for all children
        let mut transform = [0.0f32; 16];
        (transform[0], transform[5], transform[10], transform[15], transform[12]) = (1.0, 1.0, 1.0, 1.0, 100.0);
        let placement = RfChildPlacement { transform, opacity: 0.5 };
        let rect = RfRect { x: 0.0, y: 0.0, width: 40.0, height: 40.0 };
        assert_eq!(rfChildrenPlaceWith(children, 0, &rect, &placement), RF_SUCCESS);
        let space = RfChildSpace { perspective: 400.0, originX: 0.0, originY: 0.0, flags: RF_CHILD_SPACE_BACKFACE_HIDDEN_BIT };
        assert_eq!(rfChildrenSetSpace(children, &space), RF_SUCCESS);
        assert_eq!(rfChildrenPlaceWith(children, 9, &rect, &placement), RF_ERROR_INVALID_ARGUMENT);
        assert_eq!(rfChildrenPlaceWith(children, 0, &rect, std::ptr::null()), RF_ERROR_INVALID_ARGUMENT);
    }
}

unsafe extern "C" fn shift_event(_instance: *mut c_void, widget: RfWidget, event: *const RfWidgetEvent) -> u32 {
    unsafe {
        // a press moves the child back, with no layout; a tick is asked for
        if (*event).r#type == RF_WIDGET_EVENT_POINTER_DOWN {
            let mut transform = [0.0f32; 16];
            (transform[0], transform[5], transform[10], transform[15]) = (1.0, 1.0, 1.0, 1.0);
            assert_eq!(rfWidgetMoveChild(widget, 0, &RfChildPlacement { transform, opacity: 1.0 }), RF_SUCCESS);
            assert_eq!(rfWidgetSetChildSpace(widget, &RfChildSpace { perspective: 0.0, originX: 0.0, originY: 0.0, flags: 0 }), RF_SUCCESS);
            assert_eq!(rfWidgetRequestTickAt(widget, 100.0), RF_SUCCESS);
            assert_eq!(rfWidgetRequestTick(widget), RF_SUCCESS);
            return 1;
        }
    }
    0
}

#[test]
fn a_c_widget_places_a_child_with_a_transform() {
    unsafe {
        let ctx = context();
        let info = RfNativeWidgetInfo { paint: Some(no_paint), layout: Some(shift_layout), event: Some(shift_event), ..table(std::ptr::null_mut()) };
        assert_eq!(register(ctx, "shift", Some(&info), false), RF_SUCCESS);
        let root = load(ctx, r#"<box><shift style="width: 200; height: 40"><box style="background-color: #ff0000"/></shift></box>"#);
        let hit = |x: f32, y: f32| {
            let mut n: RfNode = 0;
            assert_eq!(rfHitTest(ctx, x, y, &mut n), RF_SUCCESS);
            n
        };
        let mut shift: RfNode = 0;
        assert_eq!(rfGetFirstChild(ctx, root, &mut shift), RF_SUCCESS);
        let mut child: RfNode = 0;
        assert_eq!(rfGetFirstChild(ctx, shift, &mut child), RF_SUCCESS);
        // the layout box stays; the child is drawn and hit 100 further right
        assert_eq!(layout_of(ctx, child), (0.0, 0.0, 40.0, 40.0));
        assert_eq!((hit(20.0, 20.0), hit(120.0, 20.0)), (shift, child));
        // a press on the widget: the child is moved back without a layout
        let press = RfInputEvent { sType: RF_STRUCTURE_TYPE_INPUT_EVENT, r#type: RF_INPUT_POINTER_DOWN, x: 180.0, y: 20.0, ..std::mem::zeroed() };
        let mv = RfInputEvent { r#type: RF_INPUT_POINTER_MOVE, ..press };
        assert_eq!(rfInput(ctx, &mv), RF_SUCCESS);
        assert_eq!(rfInput(ctx, &press), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 400.0, 300.0), RF_SUCCESS);
        assert_eq!((hit(20.0, 20.0), hit(120.0, 20.0)), (child, shift));
        rfDestroyContext(ctx);
    }
}

// ---- rfFinishTransitions ------------------------------------------------------

#[test]
fn finish_transitions_shows_a_new_value_at_once() {
    unsafe {
        let ctx = context();
        // (a transition far longer than the test: without the call the node would still be near 0)
        load(ctx, r#"<box style="width: 400; height: 100"><box id="ind" style="position: absolute; left: 0; width: 20; height: 10; transition: left 1000s linear"/></box>"#);
        let mut ind: RfNode = 0;
        let (id, idn) = s("ind");
        assert_eq!(rfGetNodeById(ctx, id, idn, &mut ind), RF_SUCCESS);
        assert_eq!(layout_of(ctx, ind).0, 0.0);
        // a place, not a move: there at once
        assert_eq!(rfFinishTransitions(ctx, ind), RF_SUCCESS);
        let (css, cssn) = s("left: 120");
        assert!(matches!(rfSetStyle(ctx, ind, css, cssn), RF_SUCCESS | RF_QUEUED));
        assert_eq!(rfUpdate(ctx, 400.0, 300.0), RF_SUCCESS);
        assert_eq!(layout_of(ctx, ind).0, 120.0);
        // the next change uses the transition again
        let (css, cssn) = s("left: 300");
        assert!(matches!(rfSetStyle(ctx, ind, css, cssn), RF_SUCCESS | RF_QUEUED));
        assert_eq!(rfUpdate(ctx, 400.0, 300.0), RF_SUCCESS);
        let x = layout_of(ctx, ind).0;
        assert!((120.0..125.0).contains(&x), "it glides: {x}");
        // a node that is not there
        assert_eq!(rfFinishTransitions(ctx, 0xFFFF_FFF0), RF_ERROR_INVALID_HANDLE);
        rfDestroyContext(ctx);
    }
}

// ---- rfMeasureText: a text measured without a layout pass --------------------

/// rfMeasureText gives the size a span with the style gets, from a font
/// shorthand or declarations, and the error of a bad style.
#[test]
fn measure_text_gives_the_size_of_a_span_with_the_style() {
    unsafe {
        let ctx = context();
        load(ctx, r#"<box style="font-size: 18px; flex-direction: column; align-items: flex-start"><span id="t" style="font: bold 22px/1.5 sans; letter-spacing: 1px">Fitted title</span></box>"#);
        let (id, idn) = s("t");
        let mut t: RfNode = 0;
        assert_eq!(rfGetNodeById(ctx, id, idn, &mut t), RF_SUCCESS);
        let (_, _, w, h) = layout_of(ctx, t);
        let measure = |style: &str, white_space: RfWhiteSpace, max_width: f32| {
            let (text, tn) = s("Fitted title");
            let (style, sn) = s(style);
            let info = RfMeasureTextInfo { sType: RF_STRUCTURE_TYPE_MEASURE_TEXT_INFO, pNext: std::ptr::null(), pText: text, pTextLength: tn, pStyle: style, pStyleLength: sn, maxWidth: max_width, whiteSpace: white_space, parent: 0 };
            let mut m: RfTextMetrics = std::mem::zeroed();
            (rfMeasureText(ctx, &info, &mut m), m)
        };
        let (r, m) = measure("font: bold 22px/1.5 sans; letter-spacing: 1px", RF_WHITE_SPACE_INHERIT, 0.0);
        assert_eq!(r, RF_SUCCESS);
        assert_eq!((m.sType, m.width, m.height, m.lineCount, m.textLength), (RF_STRUCTURE_TYPE_TEXT_METRICS, w, h, 1, 12));
        assert!(m.baseline > 0.0 && m.baseline < m.height);
        assert_eq!(measure("bold 22px/1.5 sans", RF_WHITE_SPACE_INHERIT, 0.0).1.height, h, "a font shorthand alone");
        // wrapped at a width, and kept on one line by white-space
        let (_, narrow) = measure("font: bold 22px/1.5 sans", RF_WHITE_SPACE_INHERIT, 80.0);
        assert_eq!((narrow.lineCount, narrow.height), (2, 66.0));
        let (_, one) = measure("font: bold 22px/1.5 sans", RF_WHITE_SPACE_NOWRAP, 80.0);
        assert_eq!(one.lineCount, 1);
        assert_eq!(measure("font-sise: 2px", RF_WHITE_SPACE_INHERIT, 0.0).0, RF_ERROR_UNKNOWN_PROPERTY);
        assert_eq!(measure("bold 22px sans; color: red", RF_WHITE_SPACE_INHERIT, 0.0).0, RF_ERROR_INVALID_ARGUMENT, "no name: value");
        assert_eq!(measure("", 42, 0.0).0, RF_ERROR_INVALID_ARGUMENT);
        rfDestroyContext(ctx);
    }
}
