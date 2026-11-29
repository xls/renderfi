//! A panic inside an exported function does not cross the C boundary: the
//! call returns `RF_ERROR_INTERNAL` and rfGetLastError names the panic.
//! The tests make the next guarded call panic on purpose (`panic_next`).

use super::*;
use std::cell::Cell;

thread_local! {
    static PANIC_NEXT: Cell<bool> = const { Cell::new(false) };
}

/// Make the next guarded call on this thread panic.
fn panic_next() {
    PANIC_NEXT.with(|p| p.set(true));
}

/// Called by `guard_or` inside its `catch_unwind` (test builds only).
pub(crate) fn maybe_panic() {
    if PANIC_NEXT.with(|p| p.replace(false)) {
        panic!("a test panic");
    }
}

fn last_error(ctx: RfContext) -> String {
    let (mut p, mut n) = (std::ptr::null(), 0usize);
    assert_eq!(unsafe { rfGetLastError(ctx, &mut p, &mut n) }, RF_SUCCESS);
    unsafe { std::str::from_utf8(std::slice::from_raw_parts(p as *const u8, n)).unwrap().to_string() }
}

fn new_context() -> RfContext {
    let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 1 };
    let mut ctx: RfContext = std::ptr::null_mut();
    assert_eq!(unsafe { rfCreateContext(&ci, &mut ctx) }, RF_SUCCESS);
    ctx
}

fn load(ctx: RfContext, markup: &str) -> RfNode {
    let mut root: RfNode = 0;
    assert_eq!(unsafe { rfLoadMarkup(ctx, markup.as_ptr() as *const c_char, markup.len(), &mut root) }, RF_SUCCESS);
    assert_eq!(unsafe { rfSetRoot(ctx, root) }, RF_SUCCESS);
    root
}

#[test]
fn a_panic_in_a_call_is_an_error_code() {
    let ctx = new_context();
    let root = load(ctx, "<box/>");
    panic_next();
    let mut count = 0u32;
    assert_eq!(unsafe { rfGetChildCount(ctx, root, &mut count) }, RF_ERROR_INTERNAL);
    assert!(last_error(ctx).contains("a test panic"), "{}", last_error(ctx));
    // the context still works
    assert_eq!(unsafe { rfUpdate(ctx, 100.0, 100.0) }, RF_SUCCESS);
    assert_eq!(unsafe { rfGetChildCount(ctx, root, &mut count) }, RF_SUCCESS);
    // functions without a result code give their fallback value
    panic_next();
    assert_eq!(rfGetApiVersion(), 0);
    panic_next();
    unsafe { rfDestroyContext(ctx) };
    unsafe { rfDestroyContext(ctx) };
}

/// What the paint callback saw.
static PAINT_RESULT: std::sync::Mutex<Vec<RfResult>> = std::sync::Mutex::new(Vec::new());

unsafe extern "C" fn create(_user: *mut c_void, _widget: RfWidget) -> *mut c_void {
    std::ptr::null_mut()
}

unsafe extern "C" fn destroy(_user: *mut c_void, _instance: *mut c_void) {}

unsafe extern "C" fn measure(_instance: *mut c_void, _widget: RfWidget, _aw: f32, _ah: f32, pw: *mut f32, ph: *mut f32) -> RfBool32 {
    unsafe {
        *pw = 50.0;
        *ph = 20.0;
    }
    1
}

unsafe extern "C" fn paint(_instance: *mut c_void, _widget: RfWidget, painter: RfPainter) {
    let r = RfRect { x: 0.0, y: 0.0, width: 10.0, height: 10.0 };
    // a call from inside a callback that panics returns to the callback
    panic_next();
    let first = unsafe { rfPaintRect(painter, &r, 0.0, 0xFF00_00FF) };
    let second = unsafe { rfPaintRect(painter, &r, 0.0, 0xFF00_00FF) };
    PAINT_RESULT.lock().unwrap().extend([first, second]);
}

#[test]
fn a_panic_in_a_call_from_a_widget_callback_is_an_error_code() {
    let ctx = new_context();
    let table = RfNativeWidgetInfo {
        sType: RF_STRUCTURE_TYPE_NATIVE_WIDGET_INFO,
        pNext: std::ptr::null(),
        userData: std::ptr::null_mut(),
        create: Some(create),
        destroy: Some(destroy),
        measure: Some(measure),
        paint: Some(paint),
        event: None,
        cursor: None,
        propsChanged: None,
        access: None,
        layout: None,
        takesText: 0,
    };
    let (name, base) = ("panic-meter", "box");
    let tci = RfTypeCreateInfo {
        sType: RF_STRUCTURE_TYPE_TYPE_CREATE_INFO,
        pNext: &table as *const RfNativeWidgetInfo as *const c_void,
        name: name.as_ptr() as *const c_char,
        nameLength: name.len(),
        base: base.as_ptr() as *const c_char,
        baseLength: base.len(),
        doc: std::ptr::null(),
        docLength: 0,
        pProperties: std::ptr::null(),
        propertyCount: 0,
        pDefaults: std::ptr::null(),
        defaultCount: 0,
        pEvents: std::ptr::null(),
        eventCount: 0,
    };
    let mut ty: RfTypeId = 0;
    assert_eq!(unsafe { rfRegisterType(ctx, &tci, &mut ty) }, RF_SUCCESS);
    load(ctx, "<box><panic-meter/></box>");
    assert_eq!(unsafe { rfUpdate(ctx, 100.0, 100.0) }, RF_SUCCESS);
    let path = std::env::temp_dir().join(format!("renderfi-capi-panic-test-{}.png", std::process::id()));
    let p = path.to_str().unwrap();
    let png = RfRenderToImageInfo { sType: RF_STRUCTURE_TYPE_RENDER_TO_IMAGE_INFO, path: p.as_ptr() as *const c_char, pathLength: p.len(), width: 100, height: 100, ..unsafe { std::mem::zeroed() } };
    assert_eq!(unsafe { rfRenderToImage(ctx, &png, std::ptr::null_mut(), std::ptr::null_mut()) }, RF_SUCCESS);
    let _ = std::fs::remove_file(&path);
    assert_eq!(*PAINT_RESULT.lock().unwrap(), [RF_ERROR_INTERNAL, RF_SUCCESS]);
    assert!(last_error(ctx).contains("a test panic"));
    unsafe { rfDestroyContext(ctx) };
}
