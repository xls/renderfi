//! Bug hunt: the C API under misuse.
//!
//! Part 1: single tests, one per bug. A test that fails because of a bug is
//! `#[ignore = "bug: ..."]`; run them with `-- --ignored`.
//! Part 2: a native widget whose callbacks call the rfWidget / rfPaint /
//! rfChildren / rfAccess functions with bad but safe arguments.
//! Part 3: a random "misuse sequence" fuzzer with a fixed seed.
//!
//! The test binary has its own allocator. On request it writes down what
//! the current thread frees and keeps that memory alive ("quarantine"). So
//! a test can prove a use after free without a real one.
#![allow(non_snake_case, clippy::missing_safety_doc, clippy::too_many_lines)]

use renderfi_c::generated::*;
use renderfi_c::*;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::ffi::{c_char, c_void};
use std::sync::Mutex;

// ---- the allocator that records frees --------------------------------------------

const FREED_SLOTS: usize = 8192;

thread_local! {
    /// Record (and do not really free) what this thread frees.
    static RECORD: Cell<bool> = const { Cell::new(false) };
    static FREED_COUNT: Cell<usize> = const { Cell::new(0) };
    static FREED: [Cell<(usize, usize)>; FREED_SLOTS] = const { [const { Cell::new((0, 0)) }; FREED_SLOTS] };
}

struct Tracking;

unsafe impl GlobalAlloc for Tracking {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        if RECORD.try_with(|r| r.get()).unwrap_or(false) {
            let _ = FREED_COUNT.try_with(|n| {
                let i = n.get();
                let _ = FREED.try_with(|f| f[i % FREED_SLOTS].set((p as usize, layout.size())));
                n.set(i + 1);
            });
            return; // quarantine: the memory stays, so a later read or write is harmless
        }
        unsafe { System.dealloc(p, layout) }
    }
}

#[global_allocator]
static ALLOC: Tracking = Tracking;

fn record(on: bool) {
    if on {
        FREED_COUNT.with(|n| n.set(0));
    }
    RECORD.with(|r| r.set(on));
}

/// Was the memory at `addr` freed while `record(true)` was on?
fn was_freed(addr: usize) -> bool {
    let n = FREED_COUNT.with(|n| n.get()).min(FREED_SLOTS);
    FREED.with(|f| f[..n].iter().any(|c| {
        let (p, size) = c.get();
        addr >= p && addr < p + size.max(1)
    }))
}

// ---- helpers ------------------------------------------------------------------------

fn s(t: &str) -> (*const c_char, usize) {
    (t.as_ptr() as *const c_char, t.len())
}

unsafe fn context_with(fonts: bool) -> RfContext {
    let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: fonts as u32 };
    let mut ctx: RfContext = std::ptr::null_mut();
    assert_eq!(unsafe { rfCreateContext(&ci, &mut ctx) }, RF_SUCCESS);
    ctx
}

unsafe fn context() -> RfContext {
    unsafe { context_with(false) }
}

unsafe fn atom(ctx: RfContext, t: &str) -> RfAtom {
    unsafe { rfIntern(ctx, t.as_ptr() as *const c_char, t.len()) }
}

unsafe fn load(ctx: RfContext, markup: &str) -> RfNode {
    let mut root = 0;
    let (m, n) = s(markup);
    unsafe {
        assert_eq!(rfLoadMarkup(ctx, m, n, &mut root), RF_SUCCESS, "markup: {}", last_error());
        assert_eq!(rfSetRoot(ctx, root), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 400.0, 300.0), RF_SUCCESS);
    }
    root
}

unsafe fn by_id(ctx: RfContext, id: &str) -> RfNode {
    let mut n = 0;
    let (p, l) = s(id);
    assert_eq!(unsafe { rfGetNodeById(ctx, p, l, &mut n) }, RF_SUCCESS, "no node '{id}'");
    n
}

fn last_error() -> String {
    let (mut p, mut n): (*const c_char, usize) = (std::ptr::null(), 0);
    unsafe {
        rfGetLastError(std::ptr::null_mut(), &mut p, &mut n);
        if p.is_null() { String::new() } else { String::from_utf8_lossy(std::slice::from_raw_parts(p.cast::<u8>(), n)).into_owned() }
    }
}

fn null_value() -> RfValue {
    RfValue { r#type: RF_VALUE_TYPE_NULL, unit: 0, integer: 0, number: [0.0; 4], string: std::ptr::null(), stringLength: 0 }
}

unsafe fn image_info(width: u32, height: u32, scale: f32) -> RfRenderToImageInfo {
    let mut info: RfRenderToImageInfo = unsafe { std::mem::zeroed() };
    info.sType = RF_STRUCTURE_TYPE_RENDER_TO_IMAGE_INFO;
    info.format = RF_IMAGE_FORMAT_RAW_RGBA8;
    (info.width, info.height, info.scale) = (width, height, scale);
    info
}

/// Panics the library caught (RF_ERROR_INTERNAL): message and place.
static PANICS: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn catch_panics() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let old = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let place = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
            let inside = place.contains("bughunt_capi");
            let msg = info.payload().downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| info.payload().downcast_ref::<String>().cloned()).unwrap_or_default();
            PANICS.lock().unwrap_or_else(|e| e.into_inner()).push(format!("{msg} @ {place}"));
            if inside {
                old(info); // a failed assert of a test: print it as usual
            }
        }));
    });
}

fn last_panic() -> String {
    PANICS.lock().unwrap_or_else(|e| e.into_inner()).last().cloned().unwrap_or_default()
}

// ---- part 1: single bugs -------------------------------------------------------------

/// BUG: `RfAction.name` (and the payload string) are promised "valid until
/// the next rfInput or rfUpdate" (spec, struct RfAction). The storage is
/// `CContext::actions.1`, which keeps only the action returned last. So the
/// next rfNextAction frees the text of the one before. An app that takes all
/// actions first and reads them after reads freed memory.
#[test]
fn action_name_is_valid_until_the_next_update() {
    unsafe {
        let ctx = context();
        for name in ["bughunt-timer-number-one", "bughunt-timer-number-two"] {
            let (p, n) = s(name);
            assert_eq!(rfSetTimer(ctx, p, n, 0, 0), RF_SUCCESS);
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        assert_eq!(rfUpdate(ctx, 100.0, 100.0), RF_SUCCESS);
        let mut first: RfAction = std::mem::zeroed();
        let mut second: RfAction = std::mem::zeroed();
        assert_eq!(rfNextAction(ctx, &mut first), RF_SUCCESS, "the first timer fired");
        assert_eq!(first.event, RF_ACTION_TIMER);
        record(true);
        assert_eq!(rfNextAction(ctx, &mut second), RF_SUCCESS, "the second timer fired");
        record(false);
        // no rfInput and no rfUpdate since: `first.name` must still be alive
        let freed = was_freed(first.name as usize);
        assert!(!freed, "the text of the first action was freed by the second rfNextAction");
        rfDestroyContext(ctx);
    }
}

struct UndoDestroy {
    ctx: RfContext,
    freed_inside_callback: bool,
    usable_inside_callback: bool,
}

unsafe extern "C" fn undo_destroys_context(data: *mut c_void, _redo: RfBool32) -> RfResult {
    let st = unsafe { &mut *(data as *mut UndoDestroy) };
    // (the test records frees around the whole rfUndoPush)
    unsafe { rfDestroyContext(st.ctx) };
    unsafe { rfDestroyContext(st.ctx) }; // a second call does nothing
    st.freed_inside_callback = was_freed(st.ctx as usize);
    // the handle is still good until rfUndoPush returns
    st.usable_inside_callback = unsafe { atom(st.ctx, "still-alive") } != 0;
    RF_SUCCESS
}

/// WAS A BUG: rfDestroyContext inside an undo callback freed the context
/// while rfUndoPush / rfUndo / rfRedo still used it: a use after free.
/// The rule now: a destroy call for a context that is in use waits. The
/// context is destroyed when the function that runs the callback returns.
#[test]
fn destroy_context_inside_an_undo_callback_is_deferred() {
    unsafe {
        let ctx = context();
        let mut st = UndoDestroy { ctx, freed_inside_callback: false, usable_inside_callback: false };
        let (label, n) = s("step");
        // (quarantine keeps the freed context readable, so this test itself is safe)
        record(true);
        let r = rfUndoPush(ctx, label, n, 0, Some(undo_destroys_context), &mut st as *mut UndoDestroy as *mut c_void, None, 1);
        record(false);
        assert_eq!(r, RF_SUCCESS);
        assert!(!st.freed_inside_callback, "rfDestroyContext freed the context while rfUndoPush was running its callback");
        assert!(st.usable_inside_callback, "the context is usable until rfUndoPush returns");
        assert!(was_freed(ctx as usize), "the context is destroyed when rfUndoPush returns");
    }
}

struct PaintDestroy {
    ctx: RfContext,
    freed_inside_callback: bool,
    paints: u32,
}

unsafe extern "C" fn paint_destroys_context(instance: *mut c_void, _w: RfWidget, _p: RfPainter) {
    let st = unsafe { &mut *(instance as *mut PaintDestroy) };
    st.paints += 1;
    unsafe { rfDestroyContext(st.ctx) };
    st.freed_inside_callback |= was_freed(st.ctx as usize);
}

/// The same rule for a native widget callback: rfDestroyContext there
/// used to do nothing at all (a void function that was refused). Now the
/// context is destroyed when the function that runs the callback returns
/// (here rfRenderToImage).
#[test]
fn destroy_context_inside_a_widget_callback_is_deferred() {
    unsafe {
        let ctx = context();
        let mut st = PaintDestroy { ctx, freed_inside_callback: false, paints: 0 };
        let table = RfNativeWidgetInfo { paint: Some(paint_destroys_context), ..native_table(&mut st as *mut PaintDestroy as *mut c_void) };
        assert_eq!(register_native(ctx, "bh-suicide", &table), RF_SUCCESS);
        let mut root = 0;
        let (m, n) = s(r#"<box><bh-suicide style="width: 10; height: 10"/></box>"#);
        assert_eq!(rfLoadMarkup(ctx, m, n, &mut root), RF_SUCCESS);
        assert_eq!(rfSetRoot(ctx, root), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 400.0, 300.0), RF_SUCCESS);
        let info = image_info(64, 48, 1.0);
        let (mut data, mut size): (*const u8, usize) = (std::ptr::null(), 0);
        record(true);
        let r = rfRenderToImage(ctx, &info, &mut data, &mut size);
        record(false);
        assert_eq!(r, RF_SUCCESS, "{}", last_error());
        assert!(st.paints > 0, "the widget was painted");
        assert!(!st.freed_inside_callback, "the context was freed inside the paint callback");
        assert!(was_freed(ctx as usize), "the context is destroyed when rfRenderToImage returns");
    }
}

struct UndoReenter {
    ctx: RfContext,
    result_in_free: Option<RfResult>,
}

unsafe extern "C" fn undo_noop(_data: *mut c_void, _redo: RfBool32) -> RfResult {
    RF_SUCCESS
}

unsafe extern "C" fn free_calls_undo(data: *mut c_void) {
    let st = unsafe { &mut *(data as *mut UndoReenter) };
    let (label, n) = s("from free");
    st.result_in_free = Some(unsafe { rfUndoPush(st.ctx, label, n, 0, Some(undo_noop), std::ptr::null_mut(), None, 0) });
}

/// BUG: the rfUndo functions are refused (RF_ERROR_BUSY) while a callback
/// of the stack runs, and rfUndoClear marks the stack running for its free
/// callbacks. rfUndoEndGroup does not: `u.stack.commit()` drops the redo
/// steps (their free callbacks run) outside of `run`. A free callback that
/// calls rfUndoPush gets a second `&mut UndoStack` while `record_at` is in
/// the middle of its work.
#[test]
fn undo_free_callback_in_end_group_cannot_reenter() {
    unsafe {
        let ctx = context();
        let mut st = UndoReenter { ctx, result_in_free: None };
        let (label, n) = s("a");
        assert_eq!(rfUndoPush(ctx, label, n, 0, Some(undo_noop), &mut st as *mut UndoReenter as *mut c_void, Some(free_calls_undo), 0), RF_SUCCESS);
        assert_eq!(rfUndo(ctx), RF_SUCCESS); // "a" can be redone now
        assert_eq!(rfUndoBeginGroup(ctx, label, n), RF_SUCCESS);
        assert_eq!(rfUndoPush(ctx, label, n, 0, Some(undo_noop), std::ptr::null_mut(), None, 0), RF_SUCCESS);
        assert_eq!(rfUndoEndGroup(ctx, 0), RF_SUCCESS); // drops the redo step "a": its free callback runs
        assert_eq!(st.result_in_free, Some(RF_ERROR_BUSY), "rfUndoPush from a free callback inside rfUndoEndGroup");
        rfDestroyContext(ctx);
    }
}

/// BUG: rfRenderToImage takes a width of up to 16384 and a scale of up to 8,
/// but a surface is at most 32767 pixels wide (`Surface::new` asserts). A
/// legal size times a legal scale panics. The boundary turns the panic into
/// RF_ERROR_INTERNAL; the caller gets no message about the limit.
#[test]
fn render_to_image_checks_the_scaled_size() {
    catch_panics();
    unsafe {
        let ctx = context();
        load(ctx, r#"<box style="width: 10; height: 10; background: #ff0000"/>"#);
        let info = image_info(16384, 4, 2.0);
        let (mut p, mut n): (*const u8, usize) = (std::ptr::null(), 0);
        let r = rfRenderToImage(ctx, &info, &mut p, &mut n);
        assert_ne!(r, RF_ERROR_INTERNAL, "a panic was caught: {}", last_panic());
        rfDestroyContext(ctx);
    }
}

unsafe fn triangle_mesh(ctx: RfContext, name: &str) {
    let v = |x: f32, y: f32| RfMeshVertex { position: [x, y, 0.0], normal: [0.0, 0.0, 1.0], uv: [0.0, 0.0], color: 0xFFFF_FFFF };
    let (verts, idx) = ([v(-1.0, -1.0), v(1.0, -1.0), v(0.0, 1.0)], [0u32, 1, 2]);
    let (p, n) = s(name);
    assert_eq!(unsafe { rfCreateMesh(ctx, p, n, verts.as_ptr(), 3, idx.as_ptr(), 3) }, RF_SUCCESS);
}

const IDENTITY: [f32; 16] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

unsafe fn scene() -> RfScene3d {
    let mut sc: RfScene3d = unsafe { std::mem::zeroed() };
    sc.sType = RF_STRUCTURE_TYPE_SCENE_3D;
    (sc.view, sc.projection, sc.samples) = (IDENTITY, IDENTITY, 1);
    sc
}

unsafe fn draw(mesh: &str) -> RfDraw3d {
    let mut d: RfDraw3d = unsafe { std::mem::zeroed() };
    d.sType = RF_STRUCTURE_TYPE_DRAW_3D;
    (d.mesh, d.meshLength) = s(mesh);
    (d.model, d.color, d.shade, d.primitive, d.cull) = (IDENTITY, 0xFFFF_0000, RF_SHADE_FLAT, RF_PRIMITIVE_TRIANGLES, RF_CULL_NONE);
    d
}

/// BUG: rfCreateTarget takes any size, and the CPU path of rfSetTargetScene
/// makes a surface of that size. Above 32767 pixels `Surface::new` panics
/// (RF_ERROR_INTERNAL). Before that the function removed the target
/// (`ui.remove_image(name)`), so the failed call also destroys the target.
#[test]
fn set_target_scene_on_a_wide_target() {
    catch_panics();
    unsafe {
        let ctx = context();
        triangle_mesh(ctx, "tri");
        let (t, tn) = s("view");
        assert_eq!(rfCreateTarget(ctx, t, tn, 40000, 2), RF_SUCCESS);
        let (sc, d) = (scene(), draw("tri"));
        let r = rfSetTargetScene(ctx, t, tn, &sc, &d, 1);
        let lost = rfResizeTarget(ctx, t, tn, 8, 8);
        assert_ne!(r, RF_ERROR_INTERNAL, "a panic was caught: {}; and then rfResizeTarget says {} ({})", last_panic(), lost, last_error());
        rfDestroyContext(ctx);
    }
}

unsafe fn headless_app(renderer: RfRendererPreference) -> RfApp {
    let (name, n) = s("bughunt");
    let info = RfAppCreateInfo { sType: RF_STRUCTURE_TYPE_APP_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, name, nameLength: n, id: std::ptr::null(), idLength: 0, version: 0, renderer, flags: RF_APP_HEADLESS_BIT };
    let mut app: RfApp = std::ptr::null_mut();
    assert_eq!(unsafe { rfCreateApp(&info, &mut app) }, RF_SUCCESS);
    app
}

fn window_info(ctx: RfContext, width: u32, height: u32) -> RfWindowCreateInfo {
    let (t, n) = s("bughunt");
    RfWindowCreateInfo {
        sType: RF_STRUCTURE_TYPE_WINDOW_CREATE_INFO,
        pNext: std::ptr::null(),
        context: ctx,
        title: t,
        titleLength: n,
        width,
        height,
        minWidth: 0,
        minHeight: 0,
        resizable: 1,
        decorations: 1,
        transparent: 0,
        material: RF_WINDOW_MATERIAL_NONE,
        quitOnClose: 1,
        acceptFileDrops: 0,
        parent: std::ptr::null_mut(),
        anchor: RfRect { x: 0.0, y: 0.0, width: 0.0, height: 0.0 },
        grab: 0,
        fullscreen: 0,
        stateKey: std::ptr::null(),
        stateKeyLength: 0,
    }
}

struct FrameDestroy {
    freed_inside_callback: bool,
    calls: u32,
}

unsafe extern "C" fn frame_destroys_app(data: *mut c_void, app: RfApp) -> RfBool32 {
    let st = unsafe { &mut *(data as *mut FrameDestroy) };
    st.calls += 1;
    // (the test records frees around the whole rfRun)
    unsafe { rfDestroyApp(app) };
    st.freed_inside_callback = was_freed(app as usize);
    1 // "go on": rfRun stops all the same, because the app is going away
}

/// WAS A BUG: rfDestroyApp inside the frame callback of rfRun freed the
/// app, and rfRun went on to write `in_frame` and `quit` into the freed
/// app. The rule now: the destroy waits. rfRun returns after the callback,
/// and the app (with its windows) is destroyed when rfRun returns.
#[test]
fn destroy_app_inside_the_frame_callback_is_deferred() {
    unsafe {
        let app = headless_app(RF_RENDERER_PREFERENCE_CPU);
        let ctx = context();
        load(ctx, r#"<box style="width: 10; height: 10"/>"#);
        let mut win: RfWindow = std::ptr::null_mut();
        assert_eq!(rfCreateWindow(app, &window_info(ctx, 64, 64), &mut win), RF_SUCCESS);
        let mut st = FrameDestroy { freed_inside_callback: false, calls: 0 };
        // (the headless loop sleeps until something happens: an event and a wake are waiting)
        test_inject(app, win, rf_platform::Event::Focused { window: rf_platform::WindowId(0), focused: true });
        rfWakeApp(app);
        record(true);
        let r = rfRun(app, Some(frame_destroys_app), &mut st as *mut FrameDestroy as *mut c_void);
        record(false);
        assert_eq!(r, RF_SUCCESS);
        assert_eq!(st.calls, 1, "rfRun stops after the callback that destroyed the app");
        assert!(!st.freed_inside_callback, "rfDestroyApp freed the app while rfRun was running");
        assert!(was_freed(app as usize), "the app is destroyed when rfRun returns");
        assert!(was_freed(win as usize), "and its window with it");
        rfDestroyContext(ctx);
    }
}

struct DrawDestroy {
    app: RfApp,
    win: RfWindow,
    ctx: RfContext,
    freed_inside_callback: bool,
    paints: u32,
}

unsafe extern "C" fn paint_destroys_everything(instance: *mut c_void, _w: RfWidget, _p: RfPainter) {
    let st = unsafe { &mut *(instance as *mut DrawDestroy) };
    st.paints += 1;
    unsafe {
        rfDestroyWindow(st.win);
        rfDestroyApp(st.app);
        rfDestroyContext(st.ctx);
    }
    st.freed_inside_callback |= was_freed(st.win as usize) || was_freed(st.app as usize) || was_freed(st.ctx as usize);
}

/// The destroy functions inside an engine callback while a window draws:
/// the window, the app and the context are all in use. They used to be
/// refused without a word (void functions). Now each one is destroyed
/// when rfRenderWindow returns.
#[test]
fn destroy_inside_a_window_draw_is_deferred() {
    unsafe {
        let app = headless_app(RF_RENDERER_PREFERENCE_CPU);
        let ctx = context();
        let mut st = DrawDestroy { app, win: std::ptr::null_mut(), ctx, freed_inside_callback: false, paints: 0 };
        let table = RfNativeWidgetInfo { paint: Some(paint_destroys_everything), ..native_table(&mut st as *mut DrawDestroy as *mut c_void) };
        assert_eq!(register_native(ctx, "bh-ender", &table), RF_SUCCESS);
        let mut root = 0;
        let (m, n) = s(r#"<box><bh-ender style="width: 10; height: 10"/></box>"#);
        assert_eq!(rfLoadMarkup(ctx, m, n, &mut root), RF_SUCCESS);
        assert_eq!(rfSetRoot(ctx, root), RF_SUCCESS);
        let mut win: RfWindow = std::ptr::null_mut();
        assert_eq!(rfCreateWindow(app, &window_info(ctx, 64, 64), &mut win), RF_SUCCESS);
        st.win = win;
        record(true);
        let r = rfRenderWindow(win);
        record(false);
        assert!(r >= 0, "rfRenderWindow: {r} ({})", last_error());
        assert!(st.paints > 0, "the widget was painted");
        assert!(!st.freed_inside_callback, "an object was freed inside the paint callback");
        assert!(was_freed(win as usize) && was_freed(app as usize) && was_freed(ctx as usize), "window, app and context are destroyed when rfRenderWindow returns");
    }
}

/// BUG: `render` (rfRenderWindow, rfRun) sets `CApp::busy`, draws, and
/// clears it. A panic in the draw is caught at the boundary, but `busy`
/// stays set: every later app and window call returns RF_ERROR_BUSY, and
/// rfDestroyApp (void) does nothing. Here the panic is the surface limit
/// (a headless window wider than 32767 pixels); any other panic in a frame
/// has the same effect.
#[test]
fn a_failed_window_draw_does_not_lock_the_app() {
    catch_panics();
    unsafe {
        let app = headless_app(RF_RENDERER_PREFERENCE_CPU);
        let ctx = context();
        load(ctx, r#"<box style="width: 10; height: 10; background: #00ff00"/>"#);
        let mut win: RfWindow = std::ptr::null_mut();
        assert_eq!(rfCreateWindow(app, &window_info(ctx, 40000, 2), &mut win), RF_SUCCESS);
        let drawn = rfRenderWindow(win);
        let after = rfPollEvents(app, 0);
        assert!(drawn != RF_ERROR_INTERNAL && after != RF_ERROR_BUSY, "rfRenderWindow: {drawn} ({}); the next rfPollEvents: {after} ({})", last_panic(), last_error());
        rfDestroyApp(app);
        rfDestroyContext(ctx);
    }
}

/// BUG: app events carry the window handle as a raw pointer
/// (`AppEvent::window`). rfDestroyWindow frees the window but leaves its
/// events in the queue. The usual loop (take an event, destroy the window
/// on CLOSE_REQUESTED, take the next event) then gets events that name the
/// freed window; any window function called with `event.window` reads
/// freed memory.
#[test]
fn events_of_a_destroyed_window_are_dropped() {
    use rf_platform as pf;
    unsafe {
        let app = headless_app(RF_RENDERER_PREFERENCE_CPU);
        let ctx = context();
        load(ctx, r#"<box style="width: 10; height: 10"/>"#);
        let mut win: RfWindow = std::ptr::null_mut();
        assert_eq!(rfCreateWindow(app, &window_info(ctx, 64, 64), &mut win), RF_SUCCESS);
        test_inject(app, win, pf::Event::CloseRequested { window: pf::WindowId(0) });
        test_inject(app, win, pf::Event::Focused { window: pf::WindowId(0), focused: false });
        rfPollEvents(app, 0);
        let mut e: RfAppEvent = std::mem::zeroed();
        let mut seen = Vec::new();
        while rfNextAppEvent(app, &mut e) == RF_SUCCESS && e.r#type != RF_APP_EVENT_CLOSE_REQUESTED {
            seen.push(e.r#type);
        }
        assert_eq!((e.r#type, e.window), (RF_APP_EVENT_CLOSE_REQUESTED, win), "the close request arrives (before it: {seen:?})");
        rfDestroyWindow(win); // the app's answer to the close request
        let mut stale = Vec::new();
        while rfNextAppEvent(app, &mut e) == RF_SUCCESS {
            if e.window == win {
                stale.push(e.r#type);
            }
        }
        assert!(stale.is_empty(), "events for the destroyed window (a freed handle) are still handed out: types {stale:?}");
        rfDestroyApp(app);
        rfDestroyContext(ctx);
    }
}

#[derive(Default)]
struct Reload {
    destroyed_old: u32,
    destroyed_new: u32,
    created: u32,
}

unsafe extern "C" fn reload_create(user: *mut c_void, _w: RfWidget) -> *mut c_void {
    unsafe { (*(user as *mut Reload)).created += 1 };
    user
}
unsafe extern "C" fn reload_paint(_i: *mut c_void, _w: RfWidget, _p: RfPainter) {}
unsafe extern "C" fn reload_destroy_old(user: *mut c_void, _i: *mut c_void) {
    unsafe { (*(user as *mut Reload)).destroyed_old += 1 };
}
unsafe extern "C" fn reload_destroy_new(user: *mut c_void, _i: *mut c_void) {
    unsafe { (*(user as *mut Reload)).destroyed_new += 1 };
}

unsafe fn register_native(ctx: RfContext, name: &str, table: &RfNativeWidgetInfo) -> RfResult {
    let mut tci: RfTypeCreateInfo = unsafe { std::mem::zeroed() };
    tci.sType = RF_STRUCTURE_TYPE_TYPE_CREATE_INFO;
    tci.pNext = table as *const RfNativeWidgetInfo as *const c_void;
    (tci.name, tci.nameLength) = s(name);
    (tci.base, tci.baseLength) = s("box");
    let mut ty = 0;
    unsafe { rfRegisterType(ctx, &tci, &mut ty) }
}

fn native_table(user: *mut c_void) -> RfNativeWidgetInfo {
    let mut t: RfNativeWidgetInfo = unsafe { std::mem::zeroed() };
    t.sType = RF_STRUCTURE_TYPE_NATIVE_WIDGET_INFO;
    t.userData = user;
    t
}

/// BUG: registering a native type again swaps the callback table of the
/// live instances (hot reload: the old code may be unloaded). An instance
/// takes the new table at its next callback (`CWidget::table()`). But
/// `Drop for CWidget` reads its own copy (`self.table.get()`) without that
/// refresh. A widget destroyed before it got another callback is destroyed
/// with the OLD destroy function and the OLD userData.
#[test]
fn a_reloaded_native_type_destroys_with_the_new_table() {
    unsafe {
        let ctx = context();
        let mut st = Reload::default();
        let user = &mut st as *mut Reload as *mut c_void;
        let old = RfNativeWidgetInfo { create: Some(reload_create), destroy: Some(reload_destroy_old), paint: Some(reload_paint), ..native_table(user) };
        assert_eq!(register_native(ctx, "bh-reload", &old), RF_SUCCESS);
        load(ctx, r#"<box><bh-reload id="w" style="width: 10; height: 10"/></box>"#);
        assert_eq!(st.created, 1, "the instance lives");
        let w = by_id(ctx, "w");
        // the plugin is loaded again: new functions
        let new = RfNativeWidgetInfo { destroy: Some(reload_destroy_new), ..old };
        assert_eq!(register_native(ctx, "bh-reload", &new), RF_SUCCESS);
        assert_eq!(rfDestroyNode(ctx, w), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 400.0, 300.0), RF_SUCCESS);
        assert_eq!((st.destroyed_old, st.destroyed_new), (0, 1), "(calls of the old destroy, calls of the new destroy)");
        rfDestroyContext(ctx);
    }
}

/// BUG: rfApplyCommands reserves the ids of its CREATE_NODE commands
/// before it applies anything (`tx.create`). On the owner thread the batch
/// stops at the first command that fails. The CREATE_NODE commands after it
/// are never applied and their ids are never released: the id allocator
/// calls them live for ever (a slot leaks per failed batch), the ids were
/// written to pNodes, and rfSetNodeUserData takes user data for a node
/// that does not exist.
#[test]
#[ignore = "bug: a failed rfApplyCommands batch leaks the ids of its later CREATE_NODE commands"]
fn a_failed_batch_releases_its_reserved_ids() {
    unsafe {
        let ctx = context();
        let root = load(ctx, r#"<box id="root"><box id="gone"/></box>"#);
        let gone = by_id(ctx, "gone");
        assert_eq!(rfDestroyNode(ctx, gone), RF_SUCCESS);
        let mut cmds: [RfCommand; 2] = std::mem::zeroed();
        (cmds[0].sType, cmds[0].r#type, cmds[0].node, cmds[0].other) = (RF_STRUCTURE_TYPE_COMMAND, RF_COMMAND_APPEND_CHILD, root, gone); // fails: a stale node
        (cmds[1].sType, cmds[1].r#type, cmds[1].name) = (RF_STRUCTURE_TYPE_COMMAND, RF_COMMAND_CREATE_NODE, atom(ctx, "box"));
        let mut made = [0u64; 2];
        let r = rfApplyCommands(ctx, cmds.as_ptr(), 2, made.as_mut_ptr());
        assert_eq!(r, RF_ERROR_INVALID_HANDLE, "the batch fails at command 0");
        let mut ty = 0;
        assert_eq!(rfGetNodeType(ctx, made[1], &mut ty), RF_ERROR_INVALID_HANDLE, "the node of command 1 was never made");
        // ... so nothing may be kept for it
        let kept = rfSetNodeUserData(ctx, made[1], 0x10 as *mut c_void);
        assert_eq!(kept, RF_ERROR_INVALID_HANDLE, "rfSetNodeUserData for the id {:#x} of a node that was never made", made[1]);
        rfDestroyContext(ctx);
    }
}

unsafe fn register_plain(ctx: RfContext, name: &str, base: &str) -> RfResult {
    let mut tci: RfTypeCreateInfo = unsafe { std::mem::zeroed() };
    tci.sType = RF_STRUCTURE_TYPE_TYPE_CREATE_INFO;
    (tci.name, tci.nameLength) = s(name);
    (tci.base, tci.baseLength) = s(base);
    let mut ty = 0;
    unsafe { rfRegisterType(ctx, &tci, &mut ty) }
}

/// BUG: a type may be registered again with another base. The registry
/// refuses only a type that names itself (`base == Some(id)`). Two types
/// that name each other make a cycle, and the loops that walk the base
/// chain have no end (`Registry::is_a`, the native widget lookup
/// `factory` in renderfi/src/native.rs): the next rfUpdate hangs.
#[test]
fn a_cycle_of_base_types_is_refused() {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || unsafe {
        let ctx = context();
        let mut st = Reload::default();
        let table = RfNativeWidgetInfo { paint: Some(reload_paint), ..native_table(&mut st as *mut Reload as *mut c_void) };
        assert_eq!(register_native(ctx, "bh-native", &table), RF_SUCCESS);
        assert_eq!(register_plain(ctx, "bh-a", "box"), RF_SUCCESS);
        assert_eq!(register_plain(ctx, "bh-b", "bh-a"), RF_SUCCESS);
        let cycle = register_plain(ctx, "bh-a", "bh-b"); // bh-a -> bh-b -> bh-a
        tx.send(format!("registered: {cycle}")).unwrap();
        if cycle == RF_SUCCESS {
            // one more type, so the lookup tables are built again
            assert_eq!(register_plain(ctx, "bh-c", "box"), RF_SUCCESS);
            load(ctx, r#"<box><bh-a/><bh-b/><bh-native/></box>"#);
            let (sel, n) = s("bh-a, bh-b");
            let mut found = 0;
            rfQuerySelector(ctx, 0, sel, n, &mut found);
        }
        tx.send("done".to_string()).unwrap();
        rfDestroyContext(ctx);
    });
    let first = rx.recv_timeout(std::time::Duration::from_secs(20)).expect("the registrations return");
    let second = rx.recv_timeout(std::time::Duration::from_secs(20));
    assert!(second.is_ok(), "{first} (0 = RF_SUCCESS: the cycle was taken), and then loading and updating a tree did not return in 20 seconds");
}

unsafe fn widgets_context(markup: &str) -> RfContext {
    unsafe {
        let ctx = context();
        assert_eq!(rfEnableWidgets(ctx), RF_SUCCESS, "{}", last_error());
        load(ctx, markup);
        ctx
    }
}

/// BUG: rfCodeEditorApplyEdits takes byte offsets and checks only
/// `start <= end`. An offset inside a character of more than one byte
/// panics in the text buffer (`Buffer::slice`, a `str` slice). Offsets from
/// a language server are UTF-16, so a caller that converts them wrong hits
/// this at once. The panic is caught (RF_ERROR_INTERNAL).
#[test]
fn code_editor_edit_inside_a_character() {
    catch_panics();
    unsafe {
        let ctx = widgets_context(r#"<box style="width: 300; height: 200"><code-editor id="ed" style="flex-grow: 1"/></box>"#);
        let ed = by_id(ctx, "ed");
        let (text, n) = s("\u{e9}\u{1F389}x"); // 2 + 4 + 1 bytes
        assert_eq!(rfCodeEditorSetText(ctx, ed, text, n), RF_SUCCESS);
        let edit = RfCodeTextEdit { start: 0, end: 5, text: std::ptr::null(), textLength: 0 };
        let r = rfCodeEditorApplyEdits(ctx, ed, &edit, 1);
        assert_ne!(r, RF_ERROR_INTERNAL, "a panic was caught: {}", last_panic());
        rfDestroyContext(ctx);
    }
}

/// BUG: rfCodeEditorFold (and unfold) with a line past the end of the
/// text indexes the per-line tables without a check (rf-syntax
/// `highlight.rs:55`, a gap buffer `get`): a panic, caught as
/// RF_ERROR_INTERNAL. The spec promises RF_EMPTY for a line that cannot
/// fold. And the caught panic leaves damage: the editor was taken out of
/// its node for the call and is not put back, so from then on every
/// rfCodeEditor function says "not a code-editor node".
#[test]
fn code_editor_fold_of_a_line_past_the_end() {
    catch_panics();
    unsafe {
        let ctx = widgets_context(r#"<box style="width: 300; height: 200"><code-editor id="ed" language="c" style="flex-grow: 1"/></box>"#);
        let ed = by_id(ctx, "ed");
        let (p, n) = s("int main() {\n  return 0;\n}\n");
        assert_eq!(rfCodeEditorSetText(ctx, ed, p, n), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 400.0, 300.0), RF_SUCCESS);
        let folded = rfCodeEditorFold(ctx, ed, 1000, 1);
        let why = last_panic();
        let after = rfCodeEditorSetText(ctx, ed, p, n);
        assert!(folded != RF_ERROR_INTERNAL && after == RF_SUCCESS, "rfCodeEditorFold(line 1000): {folded} ({why}); rfCodeEditorSetText after it: {after} ({})", last_error());
        rfDestroyContext(ctx);
    }
}

/// BUG: `Dock::remove_item` takes the resize handle next to an empty area
/// with `kids[if i == 0 { 1 } else { i - 1 }]`. A split with one child has
/// no index 1: removing the last panel of the only area of a split panics
/// (rf-widgets dock/edit.rs), caught as RF_ERROR_INTERNAL.
#[test]
#[ignore = "bug: rfDockRemovePanel panics for the last panel of a split with one area"]
fn dock_remove_the_last_panel_of_a_split_with_one_area() {
    catch_panics();
    unsafe {
        let ctx = widgets_context(
            r#"<dock id="dock" style="width: 400; height: 300">
                 <dock-split axis="row"><dock-area id="only"><dock-panel id="p" title="P"/></dock-area></dock-split>
               </dock>"#,
        );
        assert_eq!(rfDockAttach(ctx, by_id(ctx, "dock")), RF_SUCCESS, "{}", last_error());
        assert_eq!(rfUpdate(ctx, 400.0, 300.0), RF_SUCCESS);
        let r = rfDockRemovePanel(ctx, by_id(ctx, "p"));
        assert_ne!(r, RF_ERROR_INTERNAL, "a panic was caught: {}", last_panic());
        assert_ne!(rfUpdate(ctx, 400.0, 300.0), RF_ERROR_INTERNAL, "{}", last_panic());
        rfDestroyContext(ctx);
    }
}

/// BUG (the same limit as `render_to_image_checks_the_scaled_size`): an
/// image of one node is as large as the node, up to 131072 pixels
/// (`clamp(1, 16384 * 8)` in `render_node_surface`), but a surface takes
/// 32767 at most. A long list (40000 pixels tall) cannot be saved as an
/// image: the call panics, caught as RF_ERROR_INTERNAL.
#[test]
fn render_to_image_of_a_tall_node() {
    catch_panics();
    unsafe {
        let ctx = context();
        load(ctx, r#"<box style="width: 100; height: 100; overflow: scroll"><box id="tall" style="width: 10; height: 40000; flex-shrink: 0; background: #0000ff"/></box>"#);
        let tall = by_id(ctx, "tall");
        let mut rect = RfRect { x: 0.0, y: 0.0, width: 0.0, height: 0.0 };
        assert_eq!(rfGetLayout(ctx, tall, &mut rect), RF_SUCCESS);
        assert_eq!(rect.height, 40000.0, "the node is as tall as its CSS says");
        let mut info = image_info(100, 100, 1.0);
        info.node = tall;
        let (mut p, mut n): (*const u8, usize) = (std::ptr::null(), 0);
        let r = rfRenderToImage(ctx, &info, &mut p, &mut n);
        assert_ne!(r, RF_ERROR_INTERNAL, "a panic was caught: {}", last_panic());
        rfDestroyContext(ctx);
    }
}

/// BUG: the code editor looks for a bracket at the caret and one byte
/// before it (`Doc::matching_bracket`, rf-widgets code/aids.rs):
/// `line[col.min(line.len())..].chars().next().filter(|_| line.is_char_boundary(col))`.
/// The slice is made before the boundary check. With the caret right after
/// a character of more than one byte, `col - 1` is inside that character
/// and the slice panics. No misuse is needed: paste or type "é" and draw.
#[test]
fn code_editor_caret_after_a_wide_character() {
    catch_panics();
    unsafe {
        let ctx = widgets_context(r#"<box style="width: 300; height: 200"><code-editor id="ed" language="c" style="flex-grow: 1"/></box>"#);
        let ed = by_id(ctx, "ed");
        assert_eq!(rfFocus(ctx, ed), RF_SUCCESS);
        let (text, n) = s("\u{65E5}\u{672C}\u{8A9E}");
        assert_eq!(rfCodeEditorPaste(ctx, ed, text, n), RF_SUCCESS);
        let updated = rfUpdate(ctx, 400.0, 300.0);
        let info = image_info(64, 64, 1.0);
        let (mut p, mut size): (*const u8, usize) = (std::ptr::null(), 0);
        let drawn = rfRenderToImage(ctx, &info, &mut p, &mut size);
        assert!(updated != RF_ERROR_INTERNAL && drawn != RF_ERROR_INTERNAL, "rfUpdate: {updated}, rfRenderToImage: {drawn}; a panic was caught: {}", last_panic());
        rfDestroyContext(ctx);
    }
}

/// One try of `root_changes_do_not_panic`: a fresh context with a small
/// tree, the change, then a frame and a picture. Returns what failed.
unsafe fn root_change(name: &str, change: impl FnOnce(RfContext, RfNode)) -> Option<String> {
    unsafe {
        seed(7);
        let ctx = context_with(true);
        register_rough(ctx);
        // (a widget that places its children itself, and a text with a box inside:
        // the frame keeps lists of both kinds of nodes)
        let root = load(
            ctx,
            r#"<box id="root" style="width: 200; height: 100">
                 <box id="child" style="width: 50; height: 20"><text id="word">word</text></box>
                 <box id="hidden" style="display: none"><box id="inside"/></box>
                 <bh-fzl id="placer" style="width: 40; height: 20"><box id="placed" style="width: 5; height: 5"/></bh-fzl>
                 <text id="boxed">one <box style="width: 5; height: 5"/> two</text>
               </box>"#,
        );
        change(ctx, root);
        let updated = rfUpdate(ctx, 200.0, 100.0);
        let why = last_panic();
        let info = image_info(32, 32, 1.0);
        let (mut p, mut n): (*const u8, usize) = (std::ptr::null(), 0);
        let drawn = if updated == RF_ERROR_INTERNAL { RF_SUCCESS } else { rfRenderToImage(ctx, &info, &mut p, &mut n) };
        let why = if drawn == RF_ERROR_INTERNAL { last_panic() } else { why };
        rfDestroyContext(ctx);
        (updated == RF_ERROR_INTERNAL || drawn == RF_ERROR_INTERNAL).then(|| format!("{name}: rfUpdate {updated}, rfRenderToImage {drawn}: {why}"))
    }
}

unsafe fn new_box(ctx: RfContext) -> RfNode {
    let mut made = 0;
    let mut ci: RfNodeCreateInfo = unsafe { std::mem::zeroed() };
    ci.sType = RF_STRUCTURE_TYPE_NODE_CREATE_INFO;
    (ci.typeName, ci.typeNameLength) = s("box");
    assert_eq!(unsafe { rfCreateNode(ctx, &ci, &mut made) }, RF_SUCCESS);
    made
}

/// BUG (found by the fuzzer, `Option::unwrap()` on `None` at
/// renderfi/src/frame.rs:2501, the layout's `style` of a node): after some
/// changes of the root node the next frame asks the layout for the style of
/// a node that has none. The tries below are the candidates; the ones that
/// panic are named in the failure text.
#[test]
#[ignore = "bug: a frame after a root change panics in the layout (frame.rs:2501)"]
fn root_changes_do_not_panic() {
    catch_panics();
    unsafe {
        let tries: Vec<Option<String>> = vec![
            root_change("rfSetRoot(a child of the root)", |ctx, _| {
                rfSetRoot(ctx, by_id(ctx, "child"));
            }),
            root_change("rfSetRoot(a text node inside the tree)", |ctx, _| {
                rfSetRoot(ctx, by_id(ctx, "word"));
            }),
            root_change("rfSetRoot(a node inside display: none)", |ctx, _| {
                rfSetRoot(ctx, by_id(ctx, "inside"));
            }),
            root_change("rfSetRoot(a new node)", |ctx, _| {
                rfSetRoot(ctx, new_box(ctx));
            }),
            root_change("rfDestroyNode(the root)", |ctx, root| {
                rfDestroyNode(ctx, root);
            }),
            root_change("rfSetRoot(the child of a widget that places its children)", |ctx, _| {
                rfSetRoot(ctx, by_id(ctx, "placed"));
            }),
            root_change("rfSetRoot(a widget that places its children)", |ctx, _| {
                rfSetRoot(ctx, by_id(ctx, "placer"));
            }),
            root_change("rfSetRoot(a text with a box inside)", |ctx, _| {
                rfSetRoot(ctx, by_id(ctx, "boxed"));
            }),
            root_change("rfDetachNode(a widget that places its children), a style change in it", |ctx, _| {
                rfDetachNode(ctx, by_id(ctx, "placer"));
                let (css, n) = s("width: 7px");
                rfSetStyle(ctx, by_id(ctx, "placed"), css, n);
            }),
            root_change("rfSetRoot(a new node), a style change in the old tree", |ctx, _| {
                rfSetRoot(ctx, new_box(ctx));
                let (css, n) = s("width: 7px");
                rfSetStyle(ctx, by_id(ctx, "placed"), css, n);
                rfSetStyle(ctx, by_id(ctx, "word"), css, n);
            }),
            root_change("rfAppendChild(a new node, the root)", |ctx, root| {
                rfAppendChild(ctx, new_box(ctx), root);
            }),
            root_change("rfDetachNode(a child), rfSetRoot(it)", |ctx, _| {
                rfDetachNode(ctx, by_id(ctx, "child"));
                rfSetRoot(ctx, by_id(ctx, "child"));
            }),
            root_change("rfSetRoot(a child), rfDestroyNode(the old root)", |ctx, root| {
                rfSetRoot(ctx, by_id(ctx, "child"));
                rfDestroyNode(ctx, root);
            }),
            root_change("rfSetRoot(a child), rfUpdate, rfSetRoot(the old root)", |ctx, root| {
                rfSetRoot(ctx, by_id(ctx, "child"));
                rfUpdate(ctx, 200.0, 100.0);
                rfSetRoot(ctx, root);
            }),
            root_change("rfSetRoot(a new node), rfAppendChild(the new node, the old root)", |ctx, root| {
                let top = new_box(ctx);
                rfSetRoot(ctx, top);
                rfAppendChild(ctx, top, root);
            }),
        ];
        let bad: Vec<String> = tries.into_iter().flatten().collect();
        assert!(bad.is_empty(), "panics were caught:\n{}", bad.join("\n"));
    }
}

// ---- the random source --------------------------------------------------------------

thread_local! {
    static RNG: Cell<u64> = const { Cell::new(0x9E37_79B9_7F4A_7C15) };
}

fn seed(v: u64) {
    RNG.with(|r| r.set(v | 1));
}

fn rnd() -> u64 {
    RNG.with(|r| {
        let mut x = r.get();
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        r.set(x);
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    })
}

fn below(n: u64) -> u64 {
    (rnd() >> 11) % n.max(1)
}

fn chance(one_in: u64) -> bool {
    below(one_in) == 0
}

fn pick<T: Copy>(list: &[T]) -> T {
    list[below(list.len() as u64) as usize]
}

const WEIRD_F32: [f32; 16] = [0.0, -0.0, 1.0, -1.0, 0.5, 1e-30, 1e6, -1e6, 1e30, -1e30, f32::MAX, f32::MIN, f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 16_777_216.0];

/// A float: mostly a plain one, sometimes a hard one.
fn wf() -> f32 {
    if chance(4) { pick(&WEIRD_F32) } else { below(4000) as f32 / 10.0 - 50.0 }
}

fn wrect() -> RfRect {
    RfRect { x: wf(), y: wf(), width: wf(), height: wf() }
}

fn wmatrix() -> [f32; 16] {
    let mut m = IDENTITY;
    for v in &mut m {
        if chance(5) {
            *v = wf();
        }
    }
    m
}

const TEXTS: [&[u8]; 22] = [
    b"",
    b"a",
    b"box",
    b"text",
    b"Hello",
    "h\u{e9}llo w\u{f6}rld \u{1F389} \u{0645}\u{0631}\u{062D}\u{0628}\u{0627} \u{65E5}\u{672C}\u{8A9E}".as_bytes(),
    b"\xff\xfe\xfd",
    b"a\xc3",
    b"x\0y",
    b"line one\nline two\n\n\tline four\r\n",
    b"width: 10px; height: 20px",
    b"#root",
    b".row > *",
    b"*",
    b"{{{{",
    b"<box><text>hi</text></box>",
    b"  ",
    b"--rf-accent",
    b"on-click",
    b"e\xcc\x81\xcc\x81\xcc\x81\xcc\x81 zalgo \xe2\x80\x8f\xe2\x80\xae rtl",
    b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    b"1e309",
];

/// A string argument: valid text, text that is not UTF-8, NULL with length
/// 0, or NULL with a length (the library must refuse that, not read it).
fn wstr() -> (*const c_char, usize) {
    match below(40) {
        0 => (std::ptr::null(), 0),
        1 => (std::ptr::null(), 1 + below(64) as usize),
        _ => {
            let t = pick(&TEXTS);
            (t.as_ptr() as *const c_char, t.len())
        }
    }
}

fn wvalue() -> RfValue {
    let (string, stringLength) = wstr();
    RfValue {
        r#type: below(11) as RfValueType,
        unit: below(20) as RfLengthUnit,
        integer: pick(&[0i64, 1, -1, 2, 255, 0xFF00_FF00, i64::MAX, i64::MIN, 1 << 32, 7]),
        number: [wf() as f64, wf() as f64, wf() as f64, wf() as f64],
        string,
        stringLength,
    }
}

// ---- part 2: a native widget that misuses its handles -------------------------------

thread_local! {
    /// Depth of measure callbacks (a widget that measures itself).
    static MEASURE_DEPTH: Cell<u32> = const { Cell::new(0) };
    static MEASURE_DEEPEST: Cell<u32> = const { Cell::new(0) };
    /// Results that say a panic was caught, by function.
    static INTERNALS: RefCell<BTreeMap<String, String>> = const { RefCell::new(BTreeMap::new()) };
    static NATIVE_CALLS: Cell<u64> = const { Cell::new(0) };
    /// Callbacks that ran for a node that was destroyed already, by callback.
    static DEAD_CALLBACKS: RefCell<BTreeMap<&'static str, u64>> = const { RefCell::new(BTreeMap::new()) };
}

fn note_result(name: &str, r: RfResult) -> RfResult {
    if r == RF_ERROR_INTERNAL {
        let why = last_panic();
        INTERNALS.with(|m| {
            m.borrow_mut().entry(name.to_string()).or_insert(why);
        });
    }
    r
}

unsafe fn rough_style() -> (RfTextStyle, *const RfTextStyle) {
    let st = RfTextStyle { sType: if chance(10) { 0 } else { RF_STRUCTURE_TYPE_TEXT_STYLE }, pNext: std::ptr::null(), color: rnd() as u32, fontSize: wf(), bold: below(2) as u32, monospace: below(2) as u32 };
    (st, std::ptr::null())
}

/// Calls every widget may make, with bad but safe arguments.
unsafe fn rough_widget(widget: RfWidget, kind: &'static str) {
    let in_measure = kind == "measure";
    unsafe {
        let mut st: RfWidgetState = std::mem::zeroed();
        rfWidgetGetState(widget, &mut st);
        let ctx = st.context;
        for _ in 0..below(6) {
            NATIVE_CALLS.with(|n| n.set(n.get() + 1));
            match below(26) {
                0 => {
                    let mut v = null_value();
                    rfWidgetGetProperty(widget, below(400) as RfAtom, &mut v);
                }
                1 => {
                    let (p, n) = wstr();
                    let (mut v, mut vn) = (std::ptr::null(), 0usize);
                    rfWidgetGetVariable(widget, p, n, &mut v, &mut vn);
                }
                2 => {
                    let (p, n) = wstr();
                    let (style, _) = rough_style();
                    let (mut w, mut h) = (0.0, 0.0);
                    rfWidgetMeasureText(widget, p, n, if chance(3) { std::ptr::null() } else { &style }, wf(), &mut w, &mut h);
                }
                3..=5 => {
                    let (p, n) = wstr();
                    let (style, _) = rough_style();
                    let mut layout: RfTextLayout = std::ptr::null_mut();
                    if rfWidgetLayoutText(widget, p, n, if chance(3) { std::ptr::null() } else { &style }, wf(), &mut layout) == RF_SUCCESS {
                        let offsets = [0usize, 1, 2, 3, 5, n, n + 1, n.wrapping_sub(1), usize::MAX, usize::MAX / 2];
                        let mut m: RfTextMetrics = std::mem::zeroed();
                        rfTextLayoutGetMetrics(layout, &mut m);
                        let mut line: RfTextLine = std::mem::zeroed();
                        rfTextLayoutGetLine(layout, pick(&[0u32, 1, 2, u32::MAX, m.lineCount, m.lineCount.wrapping_sub(1)]), &mut line);
                        let mut caret = wrect();
                        rfTextLayoutGetCaret(layout, pick(&offsets), &mut caret);
                        let mut off = 0usize;
                        rfTextLayoutHitTest(layout, wf(), wf(), &mut off);
                        let mut rects = [wrect(); 3];
                        let mut count = below(4) as u32;
                        rfTextLayoutGetSelectionRects(layout, pick(&offsets), pick(&offsets), &mut count, if chance(3) { std::ptr::null_mut() } else { rects.as_mut_ptr() });
                    }
                }
                6 => {
                    rfWidgetRequestRepaint(widget);
                }
                7 if !in_measure => {
                    if chance(20) {
                        rfWidgetRequestLayout(widget);
                    }
                }
                8 => {
                    if chance(4) {
                        rfWidgetRequestFrame(widget);
                    }
                }
                9 => {
                    rfWidgetRequestTickAt(widget, wf() as f64);
                }
                10 => {
                    let p = RfChildPlacement { transform: wmatrix(), opacity: wf() };
                    rfWidgetMoveChild(widget, pick(&[0u32, 1, 2, 7, u32::MAX]), &p);
                }
                11 => {
                    let sp = RfChildSpace { perspective: wf(), originX: wf(), originY: wf(), flags: rnd() as u32 };
                    rfWidgetSetChildSpace(widget, &sp);
                }
                12 => {
                    if chance(4) {
                        rfWidgetFocus(widget);
                    }
                }
                13 => {
                    let (p, n) = wstr();
                    let v = wvalue();
                    rfWidgetEmit(widget, p, n, if chance(3) { std::ptr::null() } else { &v });
                }
                14 => {
                    if chance(6) {
                        let v = wvalue();
                        rfWidgetSetProperty(widget, below(400) as RfAtom, &v);
                    }
                }
                15 => {
                    let r = wrect();
                    rfWidgetSetImeArea(widget, if chance(3) { std::ptr::null() } else { &r });
                }
                16 => {
                    let mut kids = [0u64; 2];
                    let mut count = below(4) as u32;
                    rfWidgetGetChildren(widget, &mut count, if chance(3) { std::ptr::null_mut() } else { kids.as_mut_ptr() });
                }
                17 => {
                    // a child, the widget itself, a node of nowhere
                    let mut kids = [0u64; 2];
                    let mut count = 2u32;
                    rfWidgetGetChildren(widget, &mut count, kids.as_mut_ptr());
                    let node = pick(&[kids[0], kids[1], st.node, 0, u64::MAX, st.node ^ (1 << 32), st.node.wrapping_add(1)]);
                    let mut size = RfSize { width: 0.0, height: 0.0 };
                    rfWidgetMeasureChild(widget, node, wf(), wf(), &mut size);
                }
                18 => {
                    let mut mode = 0;
                    rfWidgetGetMode(widget, &mut mode);
                }
                19 => {
                    // the context is in use: these must answer BUSY or queue, and never crash
                    let mut rect = wrect();
                    assert_eq!(rfGetLayout(ctx, st.node, &mut rect), RF_ERROR_BUSY);
                    assert_eq!(rfUpdate(ctx, 10.0, 10.0), RF_ERROR_BUSY);
                    let (p, n) = s("<box/>");
                    let mut root = 0;
                    assert_eq!(rfLoadMarkup(ctx, p, n, &mut root), RF_ERROR_BUSY);
                    // (rfDestroyContext here is not refused: it waits, see
                    // `destroy_context_inside_a_widget_callback_is_deferred`)
                    let mut ud = std::ptr::null_mut();
                    if rfGetNodeUserData(ctx, st.node, &mut ud) != RF_SUCCESS {
                        // the node of this callback is not a live node
                        DEAD_CALLBACKS.with(|m| *m.borrow_mut().entry(kind).or_insert(0) += 1);
                    }
                }
                20 => {
                    // queued changes from inside a callback
                    let v = wvalue();
                    let r = rfSetProperty(ctx, st.node, below(400) as RfAtom, &v);
                    assert!(r == RF_QUEUED || r == RF_ERROR_INVALID_ARGUMENT || r == RF_SUCCESS, "rfSetProperty inside a callback: {r}");
                    if chance(40) {
                        let mut ci: RfNodeCreateInfo = std::mem::zeroed();
                        ci.sType = RF_STRUCTURE_TYPE_NODE_CREATE_INFO;
                        (ci.typeName, ci.typeNameLength) = s("box");
                        ci.parent = st.node;
                        let mut made = 0;
                        rfCreateNode(ctx, &ci, &mut made);
                    }
                }
                21 => {
                    let (p, n) = wstr();
                    rfWidgetSetRegionError(widget, p, n);
                }
                22 => {
                    // handles of the wrong kind
                    let r = wrect();
                    assert_eq!(rfPaintRect(widget as RfPainter, &r, 0.0, 0), RF_ERROR_INVALID_HANDLE);
                    assert_eq!(rfAccessEnd(widget as RfAccessBuilder), RF_ERROR_INVALID_HANDLE);
                    let mut count = 0;
                    assert_eq!(rfChildrenGetCount(widget as RfChildren, &mut count), RF_ERROR_INVALID_HANDLE);
                    assert_eq!(rfWidgetRequestRepaint(std::ptr::null_mut()), RF_ERROR_INVALID_HANDLE);
                }
                _ => {}
            }
        }
    }
}

unsafe extern "C" fn rough_measure(_i: *mut c_void, widget: RfWidget, _aw: f32, _ah: f32, pw: *mut f32, ph: *mut f32) -> RfBool32 {
    let depth = MEASURE_DEPTH.with(|d| {
        d.set(d.get() + 1);
        d.get()
    });
    MEASURE_DEEPEST.with(|d| d.set(d.get().max(depth)));
    if depth < 6 {
        unsafe { rough_widget(widget, "measure") };
    }
    MEASURE_DEPTH.with(|d| d.set(d.get() - 1));
    unsafe {
        *pw = if chance(8) { wf() } else { 40.0 };
        *ph = if chance(8) { wf() } else { 20.0 };
    }
    below(4) as u32
}

unsafe extern "C" fn rough_paint(_i: *mut c_void, widget: RfWidget, painter: RfPainter) {
    unsafe {
        rough_widget(widget, "paint");
        for _ in 0..below(10) {
            NATIVE_CALLS.with(|n| n.set(n.get() + 1));
            let r = wrect();
            match below(14) {
                0 => drop(rfPaintRect(painter, &r, wf(), rnd() as u32)),
                1 => drop(rfPaintGradient(painter, &r, wf(), rnd() as u32, rnd() as u32)),
                2 => drop(rfPaintBorder(painter, &r, wf(), wf(), rnd() as u32)),
                3 => {
                    let (p, n) = wstr();
                    let (style, _) = rough_style();
                    rfPaintText(painter, p, n, if chance(3) { std::ptr::null() } else { &style }, wf(), wf());
                }
                4 => {
                    let mut cmds = [RfDrawCommand { verb: 0, color: 0, v: [0.0; 6] }; 6];
                    for c in &mut cmds {
                        *c = RfDrawCommand { verb: below(9) as RfDrawVerb, color: rnd() as u32, v: [wf(), wf(), wf(), wf(), wf(), wf()] };
                    }
                    rfPaintPath(painter, cmds.as_ptr(), below(7) as usize);
                }
                5 => {
                    let (p, n) = pick(&[s("fz-image"), s("fz-target"), s("nope")]);
                    rfPaintImage(painter, p, n, &r);
                }
                6 => drop(rfPaintPushClip(painter, &r, wf())),
                7 => drop(rfPaintPopClip(painter)),
                8 => {
                    let (plain, m) = ([1.0f32, 0.0, 0.0, 1.0, 3.0, 4.0], [wf(), wf(), wf(), wf(), wf(), wf()]);
                    rfPaintPushTransform(painter, if chance(2) { plain.as_ptr() } else { m.as_ptr() });
                }
                9 => drop(rfPaintPopTransform(painter)),
                10 => {
                    let (p, n) = wstr();
                    let mut layout: RfTextLayout = std::ptr::null_mut();
                    if rfWidgetLayoutText(widget, p, n, std::ptr::null(), wf(), &mut layout) == RF_SUCCESS {
                        rfPaintTextLayout(painter, layout, wf(), wf(), rnd() as u32);
                    }
                }
                _ => {}
            }
        }
    }
}

unsafe extern "C" fn rough_event(_i: *mut c_void, widget: RfWidget, _e: *const RfWidgetEvent) -> RfBool32 {
    unsafe { rough_widget(widget, "event") };
    below(2) as u32
}

unsafe extern "C" fn rough_props(_i: *mut c_void, widget: RfWidget, _atoms: *const RfAtom, _n: u32) {
    unsafe { rough_widget(widget, "propsChanged") };
}

unsafe extern "C" fn rough_cursor(_i: *mut c_void, _x: f32, _y: f32) -> RfAtom {
    pick(&[0u32, 1, 5, 40, 100_000, u32::MAX])
}

unsafe extern "C" fn rough_access(_i: *mut c_void, widget: RfWidget, builder: RfAccessBuilder) {
    unsafe {
        rough_widget(widget, "access");
        for _ in 0..below(8) {
            match below(4) {
                0 => {
                    let ((role, rn), (name, nn)) = (wstr(), wstr());
                    let r = wrect();
                    rfAccessBegin(builder, pick(&[0u64, 1, 1, 2, u64::MAX]), role, rn, name, nn, &r);
                }
                1 => {
                    let (p, n) = wstr();
                    rfAccessSetValue(builder, p, n);
                }
                2 => {
                    let (p, n) = wstr();
                    rfAccessAddAction(builder, p, n);
                }
                _ => drop(rfAccessEnd(builder)),
            }
        }
    }
}

unsafe extern "C" fn rough_layout(_i: *mut c_void, widget: RfWidget, _w: f32, _h: f32, children: RfChildren) {
    unsafe {
        rough_widget(widget, "layout");
        let mut count = 0;
        rfChildrenGetCount(children, &mut count);
        for _ in 0..below(6) {
            let index = pick(&[0u32, 1, 2, count, count.wrapping_sub(1), u32::MAX]);
            let r = wrect();
            match below(6) {
                0 => {
                    let mut node = 0;
                    rfChildrenGetNode(children, index, &mut node);
                }
                1 => {
                    let mut size = RfSize { width: 0.0, height: 0.0 };
                    rfChildrenMeasure(children, index, wf(), wf(), &mut size);
                }
                2 => drop(rfChildrenPlace(children, index, &r)),
                3 => {
                    let p = RfChildPlacement { transform: wmatrix(), opacity: wf() };
                    rfChildrenPlaceWith(children, index, &r, &p);
                }
                4 => {
                    let sp = RfChildSpace { perspective: wf(), originX: wf(), originY: wf(), flags: rnd() as u32 };
                    rfChildrenSetSpace(children, &sp);
                }
                _ => {}
            }
        }
    }
}

unsafe extern "C" fn rough_inspect(_i: *mut c_void, widget: RfWidget, builder: RfInspectBuilder) {
    unsafe {
        rough_widget(widget, "inspect");
        for _ in 0..below(8) {
            let (p, n) = wstr();
            let (q, m) = wstr();
            match below(8) {
                0 => {
                    let r = wrect();
                    rfInspectBegin(builder, p, n, q, m, &r);
                }
                1 => drop(rfInspectEnd(builder)),
                2 => drop(rfInspectSetLabel(builder, p, n)),
                3 => drop(rfInspectSetState(builder, rnd() as u32)),
                4 => {
                    let v = wvalue();
                    rfInspectAddProperty(builder, p, n, &v, below(2) as u32);
                }
                5 => {
                    let (c, cn) = wstr();
                    rfInspectAddChoice(builder, p, n, q, m, c, cn, below(2) as u32);
                }
                6 => drop(rfInspectAddVariable(builder, p, n)),
                _ => drop(rfInspectSetAccessId(builder, rnd())),
            }
        }
    }
}

unsafe extern "C" fn rough_set_region(_i: *mut c_void, widget: RfWidget, _path: *const c_char, _pn: usize, _name: *const c_char, _nn: usize, _v: *const RfValue) -> RfResult {
    unsafe { rough_widget(widget, "setRegion") };
    pick(&[RF_SUCCESS, RF_ERROR_INVALID_ARGUMENT])
}

/// Register the rough widget types: `bh-fz` (no layout callback) and
/// `bh-fzl` (places its children itself).
unsafe fn register_rough(ctx: RfContext) {
    // the structs must live until rfRegisterType returns only
    let tools = RfNativeWidgetInspectInfo { sType: RF_STRUCTURE_TYPE_NATIVE_WIDGET_INSPECT_INFO, pNext: std::ptr::null(), inspect: Some(rough_inspect), setRegion: Some(rough_set_region) };
    let mut table = native_table(std::ptr::null_mut());
    table.pNext = &tools as *const RfNativeWidgetInspectInfo as *const c_void;
    table.measure = Some(rough_measure);
    table.paint = Some(rough_paint);
    table.event = Some(rough_event);
    table.cursor = Some(rough_cursor);
    table.propsChanged = Some(rough_props);
    table.access = Some(rough_access);
    unsafe {
        assert_eq!(register_native(ctx, "bh-fz", &table), RF_SUCCESS, "{}", last_error());
        table.layout = Some(rough_layout);
        assert_eq!(register_native(ctx, "bh-fzl", &table), RF_SUCCESS, "{}", last_error());
    }
}

unsafe fn input(ctx: RfContext, ty: RfInputType, x: f32, y: f32) -> RfResult {
    let mut e: RfInputEvent = unsafe { std::mem::zeroed() };
    e.sType = RF_STRUCTURE_TYPE_INPUT_EVENT;
    (e.r#type, e.x, e.y) = (ty, x, y);
    unsafe { rfInput(ctx, &e) }
}

/// The handles a callback gets, used with bad arguments for many frames.
/// Nothing may crash, and nothing may panic behind the boundary.
#[test]
fn native_widget_callbacks_with_bad_arguments() {
    catch_panics();
    seed(0xBAD_C0FFEE);
    unsafe {
        let ctx = context_with(true);
        register_rough(ctx);
        let (name, n) = s("fz-image");
        let px = [0xFF00_FF00u32; 16];
        assert_eq!(rfSetImage(ctx, name, n, 4, 4, px.as_ptr(), 16), RF_SUCCESS);
        load(
            ctx,
            r#"<box id="root" style="width: 200; height: 150; flex-direction: column">
                <bh-fz id="a" style="width: 60; height: 30"><text>inside</text></bh-fz>
                <bh-fzl id="b" style="width: 80; height: 40"><box style="width: 10; height: 10"/><text>two</text></bh-fzl>
                <bh-fz id="c" focusable="true"/>
            </box>"#,
        );
        let ids = [by_id(ctx, "a"), by_id(ctx, "b"), by_id(ctx, "c")];
        let start = renderfi::time::Instant::now();
        let mut frames = 0;
        let most: u32 = std::env::var("BH_NATIVE_FRAMES").ok().and_then(|s| s.parse().ok()).unwrap_or(3000);
        if let Some(v) = std::env::var("BH_FUZZ_SEED").ok().and_then(|s| u64::from_str_radix(s.trim_start_matches("0x"), 16).ok()) {
            seed(v);
        }
        while frames < most && start.elapsed().as_secs() < 50 {
            frames += 1;
            // a change, so the next frame measures, lays out and paints again
            let css = pick(&["width: 61px", "width: 70px; height: 33px", "padding: 3px", "width: 55px", "opacity: 0.5", "transform: rotate(10deg)"]);
            let (p, n) = s(css);
            note_result("rfSetStyle", rfSetStyle(ctx, pick(&ids), p, n));
            note_result("rfUpdate", rfUpdate(ctx, 200.0, 150.0));
            match below(6) {
                0 => {
                    let info = image_info(64, 48, 1.0);
                    let (mut data, mut size): (*const u8, usize) = (std::ptr::null(), 0);
                    note_result("rfRenderToImage", rfRenderToImage(ctx, &info, &mut data, &mut size));
                }
                1 => {
                    note_result("rfInput", input(ctx, pick(&[RF_INPUT_POINTER_MOVE, RF_INPUT_POINTER_DOWN, RF_INPUT_POINTER_UP, RF_INPUT_WHEEL]), below(200) as f32, below(150) as f32));
                }
                2 => {
                    let (mut t, mut n): (*const c_char, usize) = (std::ptr::null(), 0);
                    note_result("rfDumpAccessibility", rfDumpAccessibility(ctx, &mut t, &mut n));
                }
                3 => {
                    let (mut t, mut n): (*const c_char, usize) = (std::ptr::null(), 0);
                    note_result("rfDumpRegions", rfDumpRegions(ctx, pick(&ids), &mut t, &mut n));
                }
                4 => {
                    let ((p, n), (q, m)) = (wstr(), wstr());
                    let v = wvalue();
                    note_result("rfSetRegionProperty", rfSetRegionProperty(ctx, pick(&ids), p, n, q, m, &v));
                }
                _ => {
                    let mut a: RfAction = std::mem::zeroed();
                    while rfNextAction(ctx, &mut a) == RF_SUCCESS {}
                }
            }
        }
        rfDestroyContext(ctx);
        let deepest = MEASURE_DEEPEST.with(|d| d.get());
        let internals = INTERNALS.with(|m| m.borrow().clone());
        eprintln!("native: {frames} frames, {} calls from callbacks, deepest measure {deepest}; callbacks for destroyed nodes: {:?}", NATIVE_CALLS.with(|n| n.get()), DEAD_CALLBACKS.with(|m| m.borrow().clone()));
        assert!(internals.is_empty(), "panics behind the boundary: {internals:#?}");
        assert!(deepest < 6, "a widget that measures itself (rfWidgetMeasureChild with its own node) re-enters its measure callback without end");
    }
}

// ---- part 3: the misuse fuzzer ------------------------------------------------------

/// The last thing the fuzzer did (for the watchdog and for crashes).
static LAST_OP: Mutex<String> = Mutex::new(String::new());

struct Fuzz {
    ctxs: Vec<RfContext>,
    nodes: Vec<RfNode>,
    types: Vec<String>,
    owners: Vec<RfOwner>,
    /// User data given to nodes and not handed back yet: (context, node) -> token.
    user_data: HashMap<(usize, u64), usize>,
    /// Undo data not freed yet.
    undo_data: HashMap<usize, ()>,
    problems: BTreeMap<String, String>,
    /// The names of the last calls, the newest last.
    recent: std::collections::VecDeque<&'static str>,
    iteration: u64,
    trace: bool,
    reset: bool,
    seed: u64,
}

thread_local! {
    static FUZZ: RefCell<Option<Fuzz>> = const { RefCell::new(None) };
    static NEXT_TOKEN: Cell<usize> = const { Cell::new(0x1000) };
}

fn token() -> usize {
    NEXT_TOKEN.with(|t| {
        t.set(t.get() + 16);
        t.get()
    })
}

fn problem(key: &str, text: String) {
    FUZZ.with(|f| {
        if let Some(f) = f.borrow_mut().as_mut() {
            let recent: Vec<&str> = f.recent.iter().copied().collect();
            let at = format!("{text} (seed {:#x}, iteration {}; the calls before it: {})", f.seed, f.iteration, recent.join(" "));
            f.problems.entry(key.to_string()).or_insert(at);
        }
    });
}

unsafe extern "C" fn fuzz_nodes_destroyed(user: *mut c_void, nodes: *const RfDestroyedNode, count: u32) {
    let list = unsafe { std::slice::from_raw_parts(nodes, count as usize) };
    let mut wrong = Vec::new();
    FUZZ.with(|f| {
        // (the fuzzer state is not borrowed while the library runs)
        let mut f = f.borrow_mut();
        let f = f.as_mut().expect("fuzzing");
        for n in list {
            let kept = f.user_data.remove(&(user as usize, n.node));
            if kept.unwrap_or(0) != n.userData as usize {
                wrong.push(format!("node {:#x}: got {:#x}, kept {:#x}", n.node, n.userData as usize, kept.unwrap_or(0)));
            }
        }
    });
    if let Some(w) = wrong.first() {
        problem("user data", format!("the destroy callback handed back other user data than was set: {w}"));
    }
}

unsafe extern "C" fn fuzz_undo(_data: *mut c_void, _redo: RfBool32) -> RfResult {
    pick(&[RF_SUCCESS, RF_SUCCESS, RF_ERROR_INVALID_ARGUMENT, RF_EMPTY])
}

unsafe extern "C" fn fuzz_undo_free(data: *mut c_void) {
    let known = FUZZ.with(|f| f.borrow_mut().as_mut().expect("fuzzing").undo_data.remove(&(data as usize)).is_some());
    if !known {
        problem("undo free", format!("freeData was called twice (or for unknown data {:#x})", data as usize));
    }
}

const FUZZ_MARKUP: &str = r##"<box id="root" style="width: 400; height: 300; flex-direction: column">
    <style> .row { height: 20; color: #ff0000 } .big { font-size: 30 } </style>
    <text id="t" class="row" on-click="clicked">Hello world</text>
    <input id="in" text="typed" on-change="changed"/>
    <box id="sc" style="height: 40; overflow: scroll"><box style="height: 400"/></box>
    <tree-view id="tree" style="height: 40"/>
    <data-grid id="grid" style="height: 40"/>
    <code-editor id="ed" language="c" style="height: 40"/>
    <dock id="dock" style="height: 60">
      <dock-split axis="row">
        <dock-area id="left" size="100"><dock-panel id="p1" title="One"/></dock-area>
        <dock-area id="main"><dock-panel id="p2" title="Two"/><dock-panel id="p3" title="Three"/></dock-area>
      </dock-split>
    </dock>
    <context-menu id="menu"><menu-item id="item" on-click="menu.item">Item</menu-item></context-menu>
    <bh-fz id="fz" style="width: 50; height: 20"><box/></bh-fz>
    <bh-fzl id="fzl" style="width: 50; height: 20"><box style="width: 5; height: 5"/></bh-fzl>
</box>"##;

const CSS: [&str; 40] = [
    "width: 10px",
    "width: 1e30px",
    "height: -5px",
    "width: 100%; height: 100%",
    "transform: rotate(1e9deg) scale(0)",
    "transform: scale(1e20) translate(1e20px, -1e20px)",
    "transform: matrix(0, 0, 0, 0, 0, 0)",
    "display: grid; grid-template-columns: repeat(50, 1fr)",
    "display: grid; grid-template-columns: 0fr 1e9fr minmax(1e9px, 0px)",
    "display: none",
    "display: block",
    "display: flex; flex-wrap: wrap; gap: 1e9px",
    "font-size: 0",
    "font-size: 20000px",
    "font-size: 1e-9px",
    "padding: 1e20px",
    "margin: -1e9px",
    "opacity: 2",
    "overflow: scroll",
    "position: absolute; left: -1e9px; top: 1e9px",
    "position: fixed; inset: 0",
    "border-radius: 1e9px",
    "border: 1e6px solid red",
    "box-shadow: 0 0 500px red",
    "box-shadow: 1e9px 1e9px 0 1e9px #000",
    "filter: blur(40px)",
    "backdrop-filter: blur(3px)",
    "transition: all 0s",
    "transition: width 1s; width: 77px",
    "aspect-ratio: 0",
    "min-width: 100%; max-width: 0",
    "flex-basis: calc(100% - 1e9px); flex-grow: 1e9; flex-shrink: 0",
    "line-height: 0",
    "letter-spacing: -1000px",
    "background: linear-gradient(1e9deg, red 0%, blue 0%)",
    "width: calc(1px / 0)",
    "z-index: 2147483647",
    "white-space: nowrap; text-overflow: ellipsis; width: 3px",
    "color: #12; nonsense: 4",
    "",
];

const ATOM_NAMES: [&str; 30] = [
    "width", "height", "text", "class", "id", "style", "display", "opacity", "transform", "color", "background", "font-size", "padding", "on-click", "value", "src", "flex-grow", "grid-template-columns", "position", "left", "overflow",
    "z-index", "focusable", "language", "title", "size", "axis", "placeholder", "disabled", "text-key",
];

impl Fuzz {
    fn node(&self) -> RfNode {
        if self.nodes.is_empty() || chance(8) {
            let base = if self.nodes.is_empty() { 1 } else { pick(&self.nodes) };
            return pick(&[0, 1, u64::MAX, base ^ (1 << 32), base.wrapping_add(1), base ^ 1, 0xFFFF_FFFF, base]);
        }
        pick(&self.nodes)
    }
    fn ctx(&self) -> RfContext {
        pick(&self.ctxs)
    }
}

unsafe fn fuzz_atom(ctx: RfContext) -> RfAtom {
    if chance(10) {
        return pick(&[0u32, 99_999, u32::MAX, 3]);
    }
    unsafe { atom(ctx, pick(&ATOM_NAMES)) }
}

unsafe fn fuzz_context() -> RfContext {
    unsafe {
        let ctx = context_with(true);
        assert_eq!(rfEnableWidgets(ctx), RF_SUCCESS, "{}", last_error());
        register_rough(ctx);
        assert_eq!(rfSetNodesDestroyedCallback(ctx, Some(fuzz_nodes_destroyed), ctx as *mut c_void), RF_SUCCESS);
        let (name, n) = s("fz-image");
        let px = [0x80FF_0000u32; 16];
        assert_eq!(rfSetImage(ctx, name, n, 4, 4, px.as_ptr(), 16), RF_SUCCESS);
        load(ctx, FUZZ_MARKUP);
        assert_eq!(rfDockAttach(ctx, by_id(ctx, "dock")), RF_SUCCESS, "{}", last_error());
        ctx
    }
}

unsafe fn live_nodes(ctx: RfContext) -> Vec<RfNode> {
    let mut n = 0u32;
    unsafe {
        if rfQuerySelectorAll(ctx, 0, "*".as_ptr() as *const c_char, 1, &mut n, std::ptr::null_mut()) != RF_SUCCESS {
            return Vec::new();
        }
        let mut out = vec![0u64; n as usize];
        rfQuerySelectorAll(ctx, 0, "*".as_ptr() as *const c_char, 1, &mut n, out.as_mut_ptr());
        out.truncate(n as usize);
        out
    }
}

unsafe fn type_names(ctx: RfContext) -> Vec<String> {
    let mut n = 0u32;
    let mut out = Vec::new();
    unsafe {
        assert_eq!(rfEnumerateTypes(ctx, &mut n, std::ptr::null_mut()), RF_SUCCESS);
        let mut ids = vec![0 as RfTypeId; n as usize];
        assert_eq!(rfEnumerateTypes(ctx, &mut n, ids.as_mut_ptr()), RF_SUCCESS);
        for id in ids {
            let mut info: RfTypeInfo = std::mem::zeroed();
            if rfGetTypeInfo(ctx, id, &mut info) == RF_SUCCESS {
                let (mut p, mut len): (*const c_char, usize) = (std::ptr::null(), 0);
                if rfGetAtomName(ctx, info.name, &mut p, &mut len) == RF_SUCCESS {
                    out.push(String::from_utf8_lossy(std::slice::from_raw_parts(p.cast::<u8>(), len)).into_owned());
                }
            }
        }
    }
    out
}

/// Destroy a context and check what it handed back.
unsafe fn fuzz_destroy(ctx: RfContext) {
    unsafe { rfDestroyContext(ctx) };
    let (left_user, left_undo) = FUZZ.with(|f| {
        let mut f = f.borrow_mut();
        let f = f.as_mut().expect("fuzzing");
        let left: Vec<_> = f.user_data.keys().filter(|k| k.0 == ctx as usize).copied().collect();
        for k in &left {
            f.user_data.remove(k);
        }
        (left.len(), 0usize)
    });
    let _ = left_undo;
    if left_user > 0 {
        problem("user data leak", format!("{left_user} nodes with user data were never given to the destroy callback, also not by rfDestroyContext"));
    }
}

fn with_fuzz<R>(f: impl FnOnce(&mut Fuzz) -> R) -> R {
    FUZZ.with(|z| f(z.borrow_mut().as_mut().expect("fuzzing")))
}

/// One random call. Returns the function's name and its result.
unsafe fn fuzz_step() -> (&'static str, RfResult) {
    let (ctx, node, node2) = with_fuzz(|f| (f.ctx(), f.node(), f.node()));
    macro_rules! go {
        ($name:literal, $call:expr) => {{
            with_fuzz(|f| {
                if f.trace {
                    eprintln!("{} {}", f.iteration, $name);
                }
                if f.recent.len() == 24 {
                    f.recent.pop_front();
                }
                f.recent.push_back($name);
                *LAST_OP.lock().unwrap_or_else(|e| e.into_inner()) = format!("{} (seed {:#x}, iteration {})", $name, f.seed, f.iteration);
            });
            ($name, $call)
        }};
    }
    unsafe {
        match below(112) {
            0..=5 => {
                let ty = with_fuzz(|_f| if chance(12) { "no-such-type".to_string() } else { pick(&["box", "text", "box", "input", "bh-fz"]).to_string() });
                let ty = if chance(6) { with_fuzz(|f| f.types[below(f.types.len() as u64) as usize].clone()) } else { ty };
                let mut ci: RfNodeCreateInfo = std::mem::zeroed();
                ci.sType = if chance(50) { 0 } else { RF_STRUCTURE_TYPE_NODE_CREATE_INFO };
                (ci.typeName, ci.typeNameLength) = s(&ty);
                ci.parent = if chance(3) { 0 } else { node };
                (ci.hasInsertIndex, ci.insertIndex) = (below(2) as u32, pick(&[0u32, 1, 2, 1000, u32::MAX]));
                if chance(3) {
                    (ci.style, ci.styleLength) = s(pick(&CSS));
                }
                if chance(3) {
                    (ci.text, ci.textLength) = wstr();
                }
                if chance(4) {
                    (ci.id, ci.idLength) = wstr();
                }
                if chance(4) {
                    (ci.classes, ci.classesLength) = wstr();
                }
                let tok = token();
                if chance(3) {
                    ci.userData = tok as *mut c_void;
                }
                let mut made = 0;
                let r = go!("rfCreateNode", rfCreateNode(ctx, &ci, &mut made));
                if r.1 >= 0 && made != 0 {
                    with_fuzz(|f| {
                        f.nodes.push(made);
                        if !ci.userData.is_null() {
                            f.user_data.insert((ctx as usize, made), tok);
                        }
                    });
                }
                r
            }
            6 | 7 => go!("rfDestroyNode", rfDestroyNode(ctx, node)),
            8 | 9 => go!("rfAppendChild", rfAppendChild(ctx, node, node2)),
            10 | 11 => go!("rfInsertChild", rfInsertChild(ctx, node, pick(&[0u32, 1, 3, 1000, u32::MAX]), node2)),
            12 => go!("rfDetachNode", rfDetachNode(ctx, node)),
            13 => {
                if chance(6) {
                    go!("rfSetRoot", rfSetRoot(ctx, node))
                } else {
                    ("skip", RF_SUCCESS)
                }
            }
            14..=17 => {
                let v = wvalue();
                let a = fuzz_atom(ctx);
                go!("rfSetProperty", rfSetProperty(ctx, node, a, &v))
            }
            18 => {
                let mut v = null_value();
                let a = fuzz_atom(ctx);
                go!("rfGetProperty", rfGetProperty(ctx, node, a, &mut v))
            }
            19..=24 => {
                let (p, n) = s(pick(&CSS));
                go!("rfSetStyle", rfSetStyle(ctx, node, p, n))
            }
            25 => {
                let mut vals: [RfPropertyValue; 3] = std::mem::zeroed();
                for v in &mut vals {
                    v.sType = if chance(20) { 7 } else { RF_STRUCTURE_TYPE_PROPERTY_VALUE };
                    v.property = if chance(2) { fuzz_atom(ctx) } else { 0 };
                    (v.name, v.nameLength) = wstr();
                    v.value = wvalue();
                }
                go!("rfSetProperties", rfSetProperties(ctx, node, vals.as_ptr(), below(4) as u32))
            }
            26 | 27 => {
                let mut cmds: [RfCommand; 6] = std::mem::zeroed();
                let box_atom = atom(ctx, pick(&["box", "text", "nope-type"]));
                for (i, c) in cmds.iter_mut().enumerate() {
                    c.sType = if chance(40) { 0 } else { RF_STRUCTURE_TYPE_COMMAND };
                    c.r#type = below(9) as RfCommandType;
                    c.name = if c.r#type == RF_COMMAND_CREATE_NODE { box_atom } else { fuzz_atom(ctx) };
                    (c.node, c.other) = with_fuzz(|f| (f.node(), f.node()));
                    (c.nodeRef, c.otherRef) = (pick(&[0u32, 0, i as u32, 1, 7, u32::MAX]), pick(&[0u32, 0, i as u32, 1, 7, u32::MAX]));
                    c.index = pick(&[0u32, 1, 99, u32::MAX]);
                    c.value = wvalue();
                    if c.r#type == RF_COMMAND_SET_STYLE && chance(2) {
                        c.value.r#type = RF_VALUE_TYPE_STRING;
                        (c.value.string, c.value.stringLength) = s(pick(&CSS));
                    }
                }
                let mut made = [0u64; 6];
                let count = below(7) as u32;
                let r = go!("rfApplyCommands", rfApplyCommands(ctx, cmds.as_ptr(), count, if chance(4) { std::ptr::null_mut() } else { made.as_mut_ptr() }));
                if r.1 >= 0 {
                    with_fuzz(|f| f.nodes.extend(made.iter().take(count as usize).filter(|m| **m != 0)));
                }
                r
            }
            28..=35 => {
                let (w, h) = if chance(12) { (pick(&[0.0f32, 1.0, 1e7, f32::MAX, f32::NAN, -1.0, f32::INFINITY, 0.001]), pick(&[0.0f32, 1.0, 1e7, f32::MAX, 300.0])) } else { (100.0 + below(600) as f32, 100.0 + below(400) as f32) };
                go!("rfUpdate", rfUpdate(ctx, w, h))
            }
            36 => {
                let mut r = wrect();
                go!("rfGetLayout", rfGetLayout(ctx, node, &mut r))
            }
            37 => {
                let mut b: RfNodeBox = std::mem::zeroed();
                go!("rfGetNodeBox", rfGetNodeBox(ctx, node, &mut b))
            }
            38 => {
                let mut v = null_value();
                let a = fuzz_atom(ctx);
                go!("rfGetComputedValue", rfGetComputedValue(ctx, node, a, &mut v))
            }
            39 => {
                let (mut p, mut n): (*const c_char, usize) = (std::ptr::null(), 0);
                if chance(2) { go!("rfGetText", rfGetText(ctx, node, &mut p, &mut n)) } else { go!("rfGetTextContent", rfGetTextContent(ctx, node, &mut p, &mut n)) }
            }
            40 => {
                let mut out = 0;
                go!("rfHitTest", rfHitTest(ctx, wf(), wf(), &mut out))
            }
            41 => {
                let (p, n) = wstr();
                let mut out = [0u64; 3];
                let mut count = below(4) as u32;
                go!("rfQuerySelectorAll", rfQuerySelectorAll(ctx, if chance(2) { 0 } else { node }, p, n, &mut count, if chance(3) { std::ptr::null_mut() } else { out.as_mut_ptr() }))
            }
            42 => {
                let mut kids = [0u64; 2];
                let mut count = below(3) as u32;
                let mut out = 0;
                match below(6) {
                    0 => go!("rfGetChildren", rfGetChildren(ctx, node, &mut count, if chance(3) { std::ptr::null_mut() } else { kids.as_mut_ptr() })),
                    1 => go!("rfGetParent", rfGetParent(ctx, node, &mut out)),
                    2 => go!("rfGetNextSibling", rfGetNextSibling(ctx, node, &mut out)),
                    3 => go!("rfGetPreviousSibling", rfGetPreviousSibling(ctx, node, &mut out)),
                    4 => go!("rfGetLastChild", rfGetLastChild(ctx, node, &mut out)),
                    _ => {
                        let (p, n) = wstr();
                        go!("rfGetNodeById", rfGetNodeById(ctx, p, n, &mut out))
                    }
                }
            }
            43..=52 => {
                let mut e: RfInputEvent = std::mem::zeroed();
                e.sType = if chance(60) { 0 } else { RF_STRUCTURE_TYPE_INPUT_EVENT };
                e.r#type = below(21) as RfInputType;
                let sane = !chance(10);
                (e.x, e.y) = if sane { (below(400) as f32, below(300) as f32) } else { (wf(), wf()) };
                (e.dx, e.dy) = (wf(), wf());
                e.button = pick(&[0i32, 0, 0, 1, 2, 3, 70_000, i32::MAX, -1]);
                e.key = below(18) as RfKey;
                e.character = pick(&['a' as u32, 'z' as u32, ' ' as u32, 0x1F389, 0xD800, 0x11_0000, 0, 1, 12, 255, 300, 8, 127, 0x202E]);
                e.modifiers = rnd() as u32 & 0x1F;
                (e.text, e.textLength) = wstr();
                if chance(3) {
                    (e.data, e.dataLength) = (TEXTS[5].as_ptr() as *const c_void, below(8) as usize);
                }
                go!("rfInput", rfInput(ctx, &e))
            }
            53 | 54 => {
                let mut a: RfAction = std::mem::zeroed();
                go!("rfNextAction", rfNextAction(ctx, &mut a))
            }
            55 => go!("rfFocus", rfFocus(ctx, node)),
            56 => {
                let info = RfScrollToInfo { sType: if chance(20) { 0 } else { RF_STRUCTURE_TYPE_SCROLL_TO_INFO }, pNext: std::ptr::null(), x: wf(), y: wf(), setX: below(2) as u32, setY: below(2) as u32, behavior: below(4) as RfScrollBehavior };
                go!("rfScrollTo", rfScrollTo(ctx, node, &info))
            }
            57 => go!("rfScrollIntoView", rfScrollIntoView(ctx, node, below(5) as RfScrollAlign, below(5) as RfScrollAlign, below(4) as RfScrollBehavior)),
            58 => {
                let (p, n) = wstr();
                let a = fuzz_atom(ctx);
                go!("rfBindProperty", rfBindProperty(ctx, node, a, p, n))
            }
            59 => {
                let (p, n) = wstr();
                let mut w: RfSignalWrite = std::mem::zeroed();
                w.sType = if chance(20) { 0 } else { RF_STRUCTURE_TYPE_SIGNAL_WRITE };
                w.op = below(9) as RfSignalOp;
                (w.path, w.pathLength) = (p, n);
                w.value = wvalue();
                go!("rfWriteSignals", rfWriteSignals(ctx, &w, below(2) as u32))
            }
            60 => {
                let fields = [RfField { name: wstr().0, nameLength: 0, value: wvalue() }, RfField { name: "a".as_ptr() as *const c_char, nameLength: 1, value: wvalue() }];
                let (k, kn) = wstr();
                let rows = [RfRow { key: k, keyLength: kn, pFields: fields.as_ptr(), fieldCount: below(3) as u32 }, RfRow { key: k, keyLength: kn, pFields: std::ptr::null(), fieldCount: below(2) as u32 }];
                let (p, n) = wstr();
                let mut w: RfSignalWrite = std::mem::zeroed();
                w.sType = RF_STRUCTURE_TYPE_SIGNAL_WRITE;
                w.op = pick(&[RF_SIGNAL_OP_SET_LIST, RF_SIGNAL_OP_SPLICE_LIST, RF_SIGNAL_OP_SET_RECORD, RF_SIGNAL_OP_PATCH_ROW, RF_SIGNAL_OP_MOVE_ROW]);
                (w.path, w.pathLength) = (p, n);
                (w.pRows, w.rowCount) = (rows.as_ptr(), below(3) as u32);
                (w.pFields, w.fieldCount) = (fields.as_ptr(), below(3) as u32);
                (w.index, w.removeCount, w.toIndex) = (below(4) as u32, below(4) as u32, below(4) as u32);
                w.value = wvalue();
                go!("rfWriteSignals", rfWriteSignals(ctx, &w, 1))
            }
            61 => {
                let sheet = pick(&[
                    ".row { height: 1e9px }",
                    "* { transition: all 0.1s }",
                    "box { display: grid; grid-template-columns: repeat(3, 1fr) }",
                    "text:hover { font-size: 40px } text { color: var(--nope) }",
                    ":root { --a: var(--b); --b: var(--a) } box { width: var(--a) }",
                    "@media (min-width: 300px) { .row { display: none } }",
                    "box > box > box { opacity: 0 } }}}",
                    "",
                ]);
                let ((p, n), (q, m)) = (if chance(2) { s("fuzz") } else { wstr() }, s(sheet));
                go!("rfSetStylesheet", rfSetStylesheet(ctx, p, n, q, m))
            }
            62 => {
                let src = pick(&["<box><text>new</text></box>", "<box", "<nope/>", "<box style=\"width: 1e30\"><input text=\"x\"/></box>", "<text>&amp;&#x0;&#xD800;</text>", "<data-grid/>", "<bh-fzl><box/><box/></bh-fzl>", ""]);
                let (p, n) = s(src);
                let mut root = 0;
                let r = go!("rfLoadMarkup", rfLoadMarkup(ctx, p, n, &mut root));
                if r.1 == RF_SUCCESS {
                    with_fuzz(|f| f.nodes.push(root));
                    let parent = with_fuzz(|f| f.node());
                    rfAppendChild(ctx, parent, root);
                }
                r
            }
            63 => {
                let (p, n) = s("fz-image");
                let px = [0xFF00_00FFu32; 64];
                let (w, h) = (below(9) as u32, below(9) as u32);
                let count = if chance(6) { below(65) as usize } else { (w * h) as usize };
                go!("rfSetImage", rfSetImage(ctx, p, n, if chance(20) { u32::MAX } else { w }, if chance(20) { u32::MAX } else { h }, if chance(10) { std::ptr::null() } else { px.as_ptr() }, count))
            }
            64 => {
                let (p, n) = wstr();
                let bytes: [u8; 48] = std::array::from_fn(|i| if i < 8 { b"\x89PNG\r\n\x1a\n"[i] } else { rnd() as u8 });
                go!("rfLoadImage", rfLoadImage(ctx, p, n, bytes.as_ptr(), below(49) as usize))
            }
            65 => {
                let svg = pick(&["<svg viewBox=\"0 0 0 0\"><path d=\"M0 0 L1e30 1e30 Z\"/></svg>", "<svg width=\"1e9\" height=\"-1\"><rect width=\"nan\" height=\"5\"/></svg>", "<svg><path d=\"M 0 0 A 0 0 0 1 1 5 5 C\"/></svg>", "<svg", ""]);
                let ((p, n), (q, m)) = (s("fz-svg"), s(svg));
                go!("rfAddSvg", rfAddSvg(ctx, p, n, q, m))
            }
            66 => {
                let mut cmds = [RfDrawCommand { verb: 0, color: 0, v: [0.0; 6] }; 6];
                for c in &mut cmds {
                    *c = RfDrawCommand { verb: below(9) as RfDrawVerb, color: rnd() as u32, v: [wf(), wf(), wf(), wf(), wf(), wf()] };
                }
                let (p, n) = s("fz-drawing");
                go!("rfSetDrawing", rfSetDrawing(ctx, p, n, cmds.as_ptr(), below(7) as usize))
            }
            67 => {
                let (p, n) = s(pick(&["fz-target", "fz-image", "t2"]));
                let size = pick(&[0u32, 1, 8, 64, 100]);
                match below(4) {
                    0 => go!("rfCreateTarget", rfCreateTarget(ctx, p, n, size, pick(&[0u32, 1, 8, 64]))),
                    1 => go!("rfResizeTarget", rfResizeTarget(ctx, p, n, size, pick(&[0u32, 1, 8, 64]))),
                    2 => go!("rfDestroyTarget", rfDestroyTarget(ctx, p, n)),
                    _ => go!("rfRenderNodeToTarget", rfRenderNodeToTarget(ctx, p, n, node, pick(&[1.0f32, 0.0, -1.0, f32::NAN, 1e9, f32::INFINITY, 0.001]), rnd() as u32)),
                }
            }
            68..=70 => {
                let mut info = image_info(pick(&[0u32, 1, 2, 33, 64, 120]), pick(&[1u32, 2, 33, 64, 90]), pick(&[1.0f32, 1.0, 0.5, 2.0, 0.0, f32::NAN, -1.0, 8.0, 1e-9, 1.37]));
                info.format = pick(&[RF_IMAGE_FORMAT_RAW_RGBA8, RF_IMAGE_FORMAT_RAW_RGBA8, RF_IMAGE_FORMAT_PNG, RF_IMAGE_FORMAT_BMP, RF_IMAGE_FORMAT_AUTO, 99]);
                info.node = if chance(2) { 0 } else { node };
                (info.useBackground, info.background, info.quality) = (below(2) as u32, rnd() as u32, pick(&[0u32, 1, 100, u32::MAX]));
                let (mut data, mut size): (*const u8, usize) = (std::ptr::null(), 0);
                go!("rfRenderToImage", rfRenderToImage(ctx, &info, &mut data, &mut size))
            }
            71 => {
                if chance(2) {
                    go!("rfBeginTransaction", rfBeginTransaction(ctx))
                } else {
                    go!("rfCommitTransaction", rfCommitTransaction(ctx))
                }
            }
            72 | 73 => {
                let owner = with_fuzz(|f| if f.owners.is_empty() || chance(5) { pick(&[0u64, 1, u64::MAX, 1 << 32, (7 << 32) | 1]) } else { pick(&f.owners) });
                match below(7) {
                    0 => {
                        let (p, n) = wstr();
                        let mut o = 0;
                        let r = go!("rfCreateOwner", rfCreateOwner(ctx, p, n, &mut o));
                        if r.1 == RF_SUCCESS {
                            with_fuzz(|f| f.owners.push(o));
                        }
                        r
                    }
                    1 => go!("rfDestroyOwner", rfDestroyOwner(ctx, owner)),
                    2 | 3 => {
                        let mut prev = 0;
                        go!("rfSetCurrentOwner", rfSetCurrentOwner(ctx, if chance(3) { 0 } else { owner }, &mut prev))
                    }
                    4 => go!("rfBeginOwnerReload", rfBeginOwnerReload(ctx, owner)),
                    5 => go!("rfEndOwnerReload", rfEndOwnerReload(ctx, owner)),
                    _ => go!("rfSetOwnerBudget", rfSetOwnerBudget(ctx, owner, pick(&[0u32, 1, 1000, u32::MAX]))),
                }
            }
            74 => {
                let (p, n) = if chance(2) { s("fuzz-timer") } else { wstr() };
                if chance(3) { go!("rfCancelTimer", rfCancelTimer(ctx, p, n)) } else { go!("rfSetTimer", rfSetTimer(ctx, p, n, pick(&[0u32, 0, 1, 5, u32::MAX]), below(2) as u32)) }
            }
            75 => {
                let (p, n) = wstr();
                let d = RfDiagnostic { sType: if chance(10) { 0 } else { RF_STRUCTURE_TYPE_DIAGNOSTIC }, pNext: std::ptr::null(), severity: below(5) as RfSeverity, owner: rnd(), node, r#type: rnd() as u32, message: p, messageLength: n };
                let mut out: RfDiagnostic = std::mem::zeroed();
                if chance(2) { go!("rfReportDiagnostic", rfReportDiagnostic(ctx, &d)) } else { go!("rfNextDiagnostic", rfNextDiagnostic(ctx, &mut out)) }
            }
            76 => {
                let tok = token();
                let r = go!("rfSetNodeUserData", rfSetNodeUserData(ctx, node, if chance(4) { std::ptr::null_mut() } else { tok as *mut c_void }));
                if r.1 == RF_SUCCESS {
                    // read it back: what the library keeps is what the test keeps
                    let mut now = std::ptr::null_mut();
                    rfGetNodeUserData(ctx, node, &mut now);
                    with_fuzz(|f| {
                        if now.is_null() {
                            f.user_data.remove(&(ctx as usize, node));
                        } else {
                            f.user_data.insert((ctx as usize, node), now as usize);
                        }
                    });
                }
                r
            }
            77..=79 => {
                let (p, n) = wstr();
                match below(9) {
                    0..=2 => {
                        let tok = token();
                        with_fuzz(|f| f.undo_data.insert(tok, ()));
                        let r = go!("rfUndoPush", rfUndoPush(ctx, p, n, pick(&[0u64, 0, 1, 2]), if chance(30) { None } else { Some(fuzz_undo) }, tok as *mut c_void, Some(fuzz_undo_free), below(2) as u32));
                        if r.1 < 0 {
                            with_fuzz(|f| f.undo_data.remove(&tok)); // refused: the data stays the caller's
                        }
                        r
                    }
                    3 => go!("rfUndo", rfUndo(ctx)),
                    4 => go!("rfRedo", rfRedo(ctx)),
                    5 => go!("rfUndoBeginGroup", rfUndoBeginGroup(ctx, p, n)),
                    6 => go!("rfUndoEndGroup", rfUndoEndGroup(ctx, below(2) as u32)),
                    7 => {
                        let mut st: RfUndoState = std::mem::zeroed();
                        go!("rfUndoGetState", rfUndoGetState(ctx, &mut st))
                    }
                    _ => {
                        if chance(4) {
                            go!("rfUndoClear", rfUndoClear(ctx))
                        } else {
                            go!("rfUndoSeal", rfUndoSeal(ctx))
                        }
                    }
                }
            }
            80 => {
                let (mut p, mut n): (*const c_char, usize) = (std::ptr::null(), 0);
                match below(3) {
                    0 => go!("rfDumpTree", rfDumpTree(ctx, &mut p, &mut n)),
                    1 => go!("rfDumpAccessibility", rfDumpAccessibility(ctx, &mut p, &mut n)),
                    _ => go!("rfDumpRegions", rfDumpRegions(ctx, node, &mut p, &mut n)),
                }
            }
            81 => match below(6) {
                0 => go!("rfSetMode", rfSetMode(ctx, below(4) as RfMode)),
                1 => go!("rfSetDebugOverlay", rfSetDebugOverlay(ctx, below(2) as u32)),
                2 => go!("rfSetTextContrast", rfSetTextContrast(ctx, wf())),
                3 => go!("rfSetSubpixelOrder", rfSetSubpixelOrder(ctx, below(7) as RfSubpixelOrder)),
                4 => go!("rfSetPreferredColorScheme", rfSetPreferredColorScheme(ctx, below(4) as RfPreferredColorScheme)),
                _ => go!("rfSetImageBudget", rfSetImageBudget(ctx, pick(&[0u64, 1, 1 << 20, u64::MAX]))),
            },
            82 | 83 => {
                let tree = if chance(6) { node } else { by_id_or(ctx, "tree", node) };
                let item = pick(&[0u32, 1, 2, 3, 9, 1000, u32::MAX, u32::MAX - 1]);
                let (p, n) = wstr();
                match below(8) {
                    0 => go!("rfTreeClear", rfTreeClear(ctx, tree, pick(&[0u32, 1, 2, u32::MAX]))),
                    1 | 2 => {
                        let mut made = 0;
                        go!("rfTreeAddItem", rfTreeAddItem(ctx, tree, if chance(2) { u32::MAX } else { item }, p, n, &mut made))
                    }
                    3 => go!("rfTreeRemoveItem", rfTreeRemoveItem(ctx, tree, item)),
                    4 => {
                        let v = wvalue();
                        let (q, m) = if chance(2) { s(pick(&["label", "icon", "kind", "expanded", "lazy", "selected", "active", "data", "toggle0", "toggle31", "toggle99", "field"])) } else { (p, n) };
                        go!("rfTreeSetItem", rfTreeSetItem(ctx, tree, item, q, m, &v))
                    }
                    5 => {
                        let mut e: RfTreeEvent = std::mem::zeroed();
                        go!("rfTreeGetEvent", rfTreeGetEvent(ctx, tree, &mut e))
                    }
                    6 => {
                        let mut items = [0u32; 2];
                        let mut count = below(3) as u32;
                        go!("rfTreeGetSelection", rfTreeGetSelection(ctx, tree, &mut count, if chance(3) { std::ptr::null_mut() } else { items.as_mut_ptr() }))
                    }
                    _ => go!("rfTreeApplyMove", rfTreeApplyMove(ctx, tree)),
                }
            }
            84..=86 => {
                let grid = if chance(6) { node } else { by_id_or(ctx, "grid", node) };
                let (row, col) = (pick(&[0u32, 1, 2, 5, 1000, u32::MAX]), pick(&[0u32, 1, 2, 5, 1000, u32::MAX]));
                match below(9) {
                    0 | 1 => {
                        let mut cols: [RfGridColumn; 3] = std::mem::zeroed();
                        for (i, c) in cols.iter_mut().enumerate() {
                            c.sType = if chance(30) { 0 } else { RF_STRUCTURE_TYPE_GRID_COLUMN };
                            (c.key, c.keyLength) = s(pick(&["a", "b", "c"]));
                            (c.title, c.titleLength) = wstr();
                            c.kind = if chance(10) { 99 } else { (i as u64 + below(5)) as RfGridColumnKind % 5 };
                            (c.width, c.precision, c.flags) = (wf(), pick(&[0i32, -1, 3, 99, i32::MIN, i32::MAX]), rnd() as u32 & 7);
                            (c.options, c.optionsLength) = s(pick(&["x|y|z", "", "|||", "only"]));
                        }
                        let fields = [RfField { name: "a".as_ptr() as *const c_char, nameLength: 1, value: wvalue() }, RfField { name: "b".as_ptr() as *const c_char, nameLength: 1, value: wvalue() }, RfField { name: "c".as_ptr() as *const c_char, nameLength: 1, value: wvalue() }];
                        let rows = [RfRow { key: std::ptr::null(), keyLength: 0, pFields: fields.as_ptr(), fieldCount: below(4) as u32 }; 4];
                        go!("rfDataGridSetData", rfDataGridSetData(ctx, grid, cols.as_ptr(), below(4) as u32, rows.as_ptr(), below(5) as u32))
                    }
                    2 => {
                        let v = wvalue();
                        go!("rfDataGridSetCell", rfDataGridSetCell(ctx, grid, row, col, &v))
                    }
                    3 => {
                        let mut v = null_value();
                        go!("rfDataGridGetCell", rfDataGridGetCell(ctx, grid, row, col, &mut v))
                    }
                    4 => {
                        let mut out = 0;
                        go!("rfDataGridGetDataRow", rfDataGridGetDataRow(ctx, grid, row, &mut out))
                    }
                    5 => {
                        let mut e: RfGridEvent = std::mem::zeroed();
                        go!("rfDataGridNextEvent", rfDataGridNextEvent(ctx, grid, &mut e))
                    }
                    6 => {
                        let (mut r, mut c, mut count) = (0, 0, below(3) as u32);
                        let mut ranges: [RfGridRange; 2] = std::mem::zeroed();
                        go!("rfDataGridGetSelection", rfDataGridGetSelection(ctx, grid, &mut r, &mut c, &mut count, if chance(3) { std::ptr::null_mut() } else { ranges.as_mut_ptr() }))
                    }
                    7 => {
                        let (p, n) = if chance(2) { s("1\t2\t3\nx\ty\n\n\t\t\t\t\t\n4") } else { wstr() };
                        go!("rfDataGridPaste", rfDataGridPaste(ctx, grid, p, n))
                    }
                    _ => {
                        let ((p, n), (q, m)) = (if chance(2) { s(pick(&["text", "box", "input", "nope", "data-grid"])) } else { wstr() }, if chance(2) { s(pick(&["text=value", "a=b c=d", "=", "text"])) } else { wstr() });
                        go!("rfDataGridSetColumnTemplate", rfDataGridSetColumnTemplate(ctx, grid, col, p, n, q, m))
                    }
                }
            }
            87..=89 => {
                let ed = if chance(6) { node } else { by_id_or(ctx, "ed", node) };
                let big = [0u32, 1, 2, 3, 7, 1000, u32::MAX, u32::MAX - 1];
                match below(10) {
                    0 | 1 => {
                        let (p, n) = if chance(2) { s("int main() {\n  return 0;\n}\n\u{e9}\u{1F389}\tx\r\n") } else { wstr() };
                        go!("rfCodeEditorSetText", rfCodeEditorSetText(ctx, ed, p, n))
                    }
                    2 => {
                        let (mut p, mut n): (*const c_char, usize) = (std::ptr::null(), 0);
                        go!("rfCodeEditorGetText", rfCodeEditorGetText(ctx, ed, &mut p, &mut n))
                    }
                    3 => {
                        let (p, n) = if chance(2) { s(pick(&["c", "rust", "json", "nope", ""])) } else { wstr() };
                        go!("rfCodeEditorSetLanguage", rfCodeEditorSetLanguage(ctx, ed, p, n))
                    }
                    4 => {
                        let mut d: [RfCodeDiagnostic; 3] = std::mem::zeroed();
                        for x in &mut d {
                            x.sType = if chance(30) { 0 } else { RF_STRUCTURE_TYPE_CODE_DIAGNOSTIC };
                            (x.start, x.end) = (RfCodePosition { line: pick(&big), column: pick(&big) }, RfCodePosition { line: pick(&big), column: pick(&big) });
                            x.severity = below(5) as RfCodeSeverity;
                            (x.message, x.messageLength) = wstr();
                            (x.source, x.sourceLength) = wstr();
                        }
                        go!("rfCodeEditorSetDiagnostics", rfCodeEditorSetDiagnostics(ctx, ed, d.as_ptr(), below(4) as u32))
                    }
                    5 => {
                        let mut m: [RfCodeMarker; 3] = std::mem::zeroed();
                        for x in &mut m {
                            (x.sType, x.line, x.kind) = (RF_STRUCTURE_TYPE_CODE_MARKER, pick(&big), below(8) as RfCodeMarkerKind);
                        }
                        go!("rfCodeEditorSetMarkers", rfCodeEditorSetMarkers(ctx, ed, m.as_ptr(), below(4) as u32))
                    }
                    6 => {
                        let r = [RfCodeFoldRange { firstLine: pick(&big), lastLine: pick(&big) }, RfCodeFoldRange { firstLine: pick(&big), lastLine: pick(&big) }, RfCodeFoldRange { firstLine: 0, lastLine: 2 }];
                        go!("rfCodeEditorSetFoldRanges", rfCodeEditorSetFoldRanges(ctx, ed, r.as_ptr(), below(4) as u32))
                    }
                    7 => go!("rfCodeEditorFold", rfCodeEditorFold(ctx, ed, pick(&big), below(2) as u32)),
                    8 => {
                        let offs = [0u64, 1, 2, 3, 5, 13, 30, 31, 32, 33, 1000, u64::MAX, u64::MAX - 1, 1 << 40];
                        let mut e: [RfCodeTextEdit; 3] = std::mem::zeroed();
                        for x in &mut e {
                            (x.start, x.end) = (pick(&offs), pick(&offs));
                            (x.text, x.textLength) = wstr();
                        }
                        go!("rfCodeEditorApplyEdits", rfCodeEditorApplyEdits(ctx, ed, e.as_ptr(), below(4) as u32))
                    }
                    _ => {
                        if chance(2) {
                            let (p, n) = wstr();
                            go!("rfCodeEditorPaste", rfCodeEditorPaste(ctx, ed, p, n))
                        } else {
                            let mut e: RfCodeEvent = std::mem::zeroed();
                            go!("rfCodeEditorNextEvent", rfCodeEditorNextEvent(ctx, ed, &mut e))
                        }
                    }
                }
            }
            90 | 91 => {
                let pick_id = |ids: &[&str]| if chance(5) { node } else { by_id_or(ctx, pick(ids), node) };
                match below(8) {
                    0 => go!("rfDockAttach", rfDockAttach(ctx, if chance(3) { node } else { by_id_or(ctx, "dock", node) })),
                    1 => {
                        let (mut p, mut n): (*const c_char, usize) = (std::ptr::null(), 0);
                        go!("rfDockSaveLayout", rfDockSaveLayout(ctx, pick_id(&["dock", "left", "p1"]), &mut p, &mut n))
                    }
                    2 => {
                        let (mut p, mut n): (*const c_char, usize) = (std::ptr::null(), 0);
                        let dock = pick_id(&["dock"]);
                        // a saved layout, cut at a random place: text the app kept from an older version
                        if rfDockSaveLayout(ctx, dock, &mut p, &mut n) == RF_SUCCESS && chance(2) {
                            let text = std::slice::from_raw_parts(p.cast::<u8>(), n).to_vec();
                            let cut = below(text.len() as u64 + 1) as usize;
                            go!("rfDockRestoreLayout", rfDockRestoreLayout(ctx, dock, text.as_ptr() as *const c_char, cut))
                        } else {
                            let (q, m) = wstr();
                            go!("rfDockRestoreLayout", rfDockRestoreLayout(ctx, dock, q, m))
                        }
                    }
                    3 | 4 => go!("rfDockMovePanel", rfDockMovePanel(ctx, pick_id(&["p1", "p2", "p3", "left", "dock"]), pick_id(&["left", "main", "p1", "dock"]), below(6) as RfDockZone)),
                    5 => go!("rfDockRemovePanel", rfDockRemovePanel(ctx, pick_id(&["p1", "p2", "p3", "left"]))),
                    6 => go!("rfDockActivatePanel", rfDockActivatePanel(ctx, pick_id(&["p1", "p2", "p3", "main"]))),
                    _ => go!("rfDockToggleMaximize", rfDockToggleMaximize(ctx, pick_id(&["left", "main", "p1", "dock"]))),
                }
            }
            92 => {
                let ((p, n), (q, m), (a, an)) = (wstr(), wstr(), wstr());
                match below(4) {
                    0 => go!("rfOpenContextMenu", rfOpenContextMenu(ctx, if chance(3) { node } else { by_id_or(ctx, "menu", node) }, wf(), wf())),
                    1 => {
                        let mut toast = 0;
                        let mut info: RfToastInfo = std::mem::zeroed();
                        info.sType = if chance(20) { RF_STRUCTURE_TYPE_ACTION } else { RF_STRUCTURE_TYPE_TOAST_INFO };
                        (info.text, info.textLength, info.kind, info.timeoutMs) = (p, n, below(5) as RfToastKind, pick(&[0u32, 1, 100, u32::MAX]));
                        (info.actionLabel, info.actionLabelLength, info.actionName, info.actionNameLength) = (q, m, a, an);
                        if chance(2) {
                            (info.title, info.titleLength, info.group, info.groupLength) = (q, m, a, an);
                        }
                        info.sticky = below(2) as RfBool32;
                        let r = go!("rfShowToast", rfShowToast(ctx, &info, &mut toast));
                        if r.1 == RF_SUCCESS {
                            with_fuzz(|f| f.nodes.push(toast));
                        }
                        r
                    }
                    2 => match below(3) {
                        0 => go!("rfClearToasts", rfClearToasts(ctx, if chance(2) { std::ptr::null() } else { q }, m)),
                        1 => go!("rfSetToastPlacement", rfSetToastPlacement(ctx, below(8) as RfToastPlacement)),
                        _ => go!("rfDismissToast", rfDismissToast(ctx, node)),
                    },
                    _ => {
                        let v = [wvalue(), wvalue()];
                        go!("rfPropertyGridSetValues", rfPropertyGridSetValues(ctx, node, p, n, v.as_ptr(), below(3) as u32))
                    }
                }
            }
            93 => {
                // a mesh and a scene on a small target, drawn by the CPU
                let verts: [RfMeshVertex; 4] = std::array::from_fn(|_| RfMeshVertex { position: [wf(), wf(), wf()], normal: [wf(), wf(), wf()], uv: [wf(), wf()], color: rnd() as u32 });
                let idx: [u32; 7] = std::array::from_fn(|_| below(5) as u32);
                let (p, n) = s("fz-mesh");
                go!("rfCreateMesh", rfCreateMesh(ctx, p, n, verts.as_ptr(), below(5) as u32, idx.as_ptr(), below(8) as u32))
            }
            94 | 95 => {
                let (t, tn) = s("fz-target");
                rfCreateTarget(ctx, t, tn, 1 + below(40) as u32, 1 + below(40) as u32);
                let mut sc = scene();
                (sc.view, sc.projection, sc.samples, sc.clearColor) = (wmatrix(), wmatrix(), pick(&[0u32, 1, 4, 99]), rnd() as u32);
                sc.light = [wf(), wf(), wf()];
                let mut d = [draw("fz-mesh"), draw("fz-mesh")];
                for x in &mut d {
                    (x.model, x.shade, x.primitive, x.cull) = (wmatrix(), below(5) as RfShade, below(4) as RfPrimitive, below(4) as RfCull);
                    (x.size, x.depthBias, x.inflate, x.specular) = (wf(), wf(), wf(), wf());
                    (x.depthTest, x.depthWrite) = (below(2) as u32, below(2) as u32);
                }
                go!("rfSetTargetScene", rfSetTargetScene(ctx, t, tn, &sc, d.as_ptr(), below(3) as u32))
            }
            96 => {
                let (p, n) = wstr();
                match below(4) {
                    0 => go!("rfIntern", if rfIntern(ctx, p, n) == 0 { RF_EMPTY } else { RF_SUCCESS }),
                    1 => {
                        let (mut q, mut m): (*const c_char, usize) = (std::ptr::null(), 0);
                        go!("rfGetAtomName", rfGetAtomName(ctx, fuzz_atom(ctx), &mut q, &mut m))
                    }
                    2 => {
                        let mut info: RfPropertyInfo = std::mem::zeroed();
                        go!("rfGetPropertyInfo", rfGetPropertyInfo(ctx, pick(&[0u32, 1, 2, 5, 40, 1000, u32::MAX]), pick(&[0u32, 1, 50, u32::MAX]), &mut info))
                    }
                    _ => {
                        let mut info: RfEventInfo = std::mem::zeroed();
                        go!("rfGetEventInfo", rfGetEventInfo(ctx, pick(&[0u32, 1, 2, 5, 40, 1000, u32::MAX]), pick(&[0u32, 1, 50, u32::MAX]), &mut info))
                    }
                }
            }
            97 => {
                // a type registered again and again, with random properties
                let mut props: [RfPropertyDesc; 2] = std::mem::zeroed();
                for d in &mut props {
                    d.sType = if chance(30) { 0 } else { RF_STRUCTURE_TYPE_PROPERTY_DESC };
                    (d.name, d.nameLength) = if chance(2) { s(pick(&["level", "mode", "width", "text"])) } else { wstr() };
                    d.valueType = below(11) as RfValueType;
                    d.flags = rnd() as u32;
                    d.defaultValue = wvalue();
                    (d.keywords, d.keywordsLength) = s(pick(&["a|b|c", "", "|", "x"]));
                }
                let mut ev: RfEventDesc = std::mem::zeroed();
                ev.sType = RF_STRUCTURE_TYPE_EVENT_DESC;
                (ev.name, ev.nameLength) = wstr();
                (ev.handler, ev.handlerLength) = wstr();
                ev.payloadType = below(11) as RfValueType;
                let mut tci: RfTypeCreateInfo = std::mem::zeroed();
                tci.sType = RF_STRUCTURE_TYPE_TYPE_CREATE_INFO;
                // (no cycles of base types here: that hang has its own test)
                let (name, base) = pick(&[("fz-type", "box"), ("fz-type", "text"), ("fz-type", "nope"), ("fz-type", ""), ("fz-type2", "fz-type"), ("fz-type2", "box"), ("box", ""), ("text", ""), ("bh-fz", "box"), ("fz-type", "fz-type")]);
                (tci.name, tci.nameLength) = s(name);
                (tci.base, tci.baseLength) = s(base);
                (tci.pProperties, tci.propertyCount) = (props.as_ptr(), below(3) as u32);
                (tci.pEvents, tci.eventCount) = (&ev, below(2) as u32);
                let mut ty = 0;
                if chance(3) { go!("rfRegisterType", rfRegisterType(ctx, &tci, &mut ty)) } else { ("skip", RF_SUCCESS) }
            }
            98 => {
                let (p, n) = s(pick(&["<component name=\"fz-card\" scoped><box><slot/></box></component>", "<component name=\"box\" scoped><box/></component>", "<component name=\"fz-loop\" scoped><fz-loop/></component>", "<component", ""]));
                if chance(3) { go!("rfLoadComponents", rfLoadComponents(ctx, p, n)) } else { ("skip", RF_SUCCESS) }
            }
            99 => {
                let (p, n) = wstr();
                let (q, m) = if chance(2) { s("hello = Hallo\nbye = Tsch\u{fc}ss {name}\n= =\n") } else { wstr() };
                if chance(2) { go!("rfSetLanguageText", rfSetLanguageText(ctx, p, n, q, m)) } else { go!("rfUseLanguage", rfUseLanguage(ctx, p, n)) }
            }
            100 => {
                let ((p, n), (q, m)) = (wstr(), wstr());
                let v = wvalue();
                go!("rfSetRegionProperty", rfSetRegionProperty(ctx, node, p, n, q, m, &v))
            }
            101 => {
                let mut r = wrect();
                let (mut p, mut n): (*const c_char, usize) = (std::ptr::null(), 0);
                if chance(2) { go!("rfGetImeArea", rfGetImeArea(ctx, &mut r)) } else { go!("rfAcceptDrop", rfAcceptDrop(ctx, &mut p, &mut n)) }
            }
            102 => {
                // a document from an untrusted source, with the default policy
                let src = pick(&["<box><text>doc</text></box>", "<box onclick=\"x\"><include src=\"../../etc/passwd\"/></box>", "<style>* { width: 1e30 }</style><box/>", "<box", ""]);
                let mut info: RfDocumentInfo = std::mem::zeroed();
                info.sType = if chance(20) { 0 } else { RF_STRUCTURE_TYPE_DOCUMENT_INFO };
                info.sourceType = below(4) as RfDocumentSourceType;
                (info.pData, info.dataLength) = (src.as_ptr(), src.len());
                match below(3) {
                    0 => go!("rfLoadDocument", rfLoadDocument(ctx, node, &info)),
                    1 => go!("rfUnloadDocument", rfUnloadDocument(ctx, node)),
                    _ => {
                        let mut out = 0;
                        go!("rfGetDocument", rfGetDocument(ctx, node, &mut out))
                    }
                }
            }
            _ => ("skip", RF_SUCCESS),
        }
    }
}

unsafe fn by_id_or(ctx: RfContext, id: &str, other: RfNode) -> RfNode {
    let mut n = 0;
    let (p, l) = s(id);
    if unsafe { rfGetNodeById(ctx, p, l, &mut n) } == RF_SUCCESS { n } else { other }
}

/// Run the fuzzer for one seed. Returns the problems it found.
fn fuzz_run(seed_value: u64, iterations: u64, seconds: u64) -> BTreeMap<String, String> {
    catch_panics();
    seed(seed_value);
    let trace = std::env::var("BH_FUZZ_TRACE").is_ok();
    unsafe {
        FUZZ.with(|f| *f.borrow_mut() = Some(Fuzz { ctxs: Vec::new(), nodes: Vec::new(), types: Vec::new(), owners: Vec::new(), user_data: HashMap::new(), undo_data: HashMap::new(), problems: BTreeMap::new(), recent: Default::default(), iteration: 0, trace, reset: false, seed: seed_value }));
        let (a, b) = (fuzz_context(), fuzz_context());
        let (types, nodes) = (type_names(a), [live_nodes(a), live_nodes(b)].concat());
        with_fuzz(|f| (f.ctxs, f.types, f.nodes) = (vec![a, b], types, nodes));
        let start = renderfi::time::Instant::now();
        let mut counts: BTreeMap<&'static str, [u64; 2]> = BTreeMap::new();
        for i in 0..iterations {
            if start.elapsed().as_secs() >= seconds {
                eprintln!("fuzz seed {seed_value:#x}: stopped by the clock after {i} iterations");
                break;
            }
            with_fuzz(|f| f.iteration = i);
            let (name, r) = fuzz_step();
            let c = counts.entry(name).or_default();
            c[0] += 1;
            c[1] += (r >= 0) as u64;
            if r == RF_ERROR_INTERNAL {
                let why = last_panic();
                let place = why.rsplit(" @ ").next().unwrap_or_default().to_string();
                problem(&format!("panic in {name} @ {place}"), format!("{name} returned RF_ERROR_INTERNAL: {why}"));
                with_fuzz(|f| f.reset = true);
            }
            // from time to time: fresh contexts (a caught panic may have left one in a bad state)
            let reset = with_fuzz(|f| std::mem::take(&mut f.reset)) || i % 1500 == 1499 || (i % 100 == 99 && with_fuzz(|f| f.ctxs.clone()).iter().any(|c| live_nodes(*c).len() > 400));
            if reset {
                for c in with_fuzz(|f| std::mem::take(&mut f.ctxs)) {
                    // an open transaction of this thread belongs to the context
                    rfCommitTransaction(c);
                    fuzz_destroy(c);
                }
                let (a, b) = (fuzz_context(), fuzz_context());
                let nodes = [live_nodes(a), live_nodes(b)].concat();
                with_fuzz(|f| {
                    (f.ctxs, f.nodes) = (vec![a, b], nodes);
                    f.owners.clear();
                });
            } else if i % 64 == 63 {
                let ctxs = with_fuzz(|f| f.ctxs.clone());
                let live = [live_nodes(ctxs[0]), live_nodes(ctxs[1])].concat();
                with_fuzz(|f| {
                    // keep some stale ids on purpose
                    f.nodes.truncate(64);
                    f.nodes.extend(live);
                });
            }
        }
        for c in with_fuzz(|f| std::mem::take(&mut f.ctxs)) {
            rfCommitTransaction(c);
            fuzz_destroy(c);
        }
        let left_undo = with_fuzz(|f| f.undo_data.len());
        if left_undo > 0 {
            problem("undo leak", format!("{left_undo} undo steps were never freed (freeData not called), also not by rfDestroyContext"));
        }
        eprintln!("fuzz seed {seed_value:#x}: callbacks that ran for a destroyed node: {:?}", DEAD_CALLBACKS.with(|m| std::mem::take(&mut *m.borrow_mut())));
        if std::env::var("BH_FUZZ_COUNTS").is_ok() {
            for (name, [calls, ok]) in &counts {
                eprintln!("{name}: {calls} calls, {ok} without an error");
            }
        }
        let mut problems = FUZZ.with(|f| f.borrow_mut().take()).expect("fuzzing").problems;
        for (k, v) in INTERNALS.with(|m| std::mem::take(&mut *m.borrow_mut())) {
            problems.entry(format!("panic in {k} (native callback frames)")).or_insert(v);
        }
        problems
    }
}

/// Ends the process with the last call when a fuzz test hangs.
fn watchdog(seconds: u64) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = done.clone();
    std::thread::spawn(move || {
        let start = renderfi::time::Instant::now();
        while start.elapsed().as_secs() < seconds {
            std::thread::sleep(std::time::Duration::from_millis(200));
            if flag.load(std::sync::atomic::Ordering::Relaxed) {
                return;
            }
        }
        eprintln!("bughunt watchdog: no end after {seconds} s; the last call was: {}", LAST_OP.lock().unwrap_or_else(|e| e.into_inner()));
        std::process::abort();
    });
    done
}

fn fuzz_seed() -> u64 {
    std::env::var("BH_FUZZ_SEED").ok().and_then(|s| u64::from_str_radix(s.trim_start_matches("0x"), 16).ok()).unwrap_or(0x5EED_0001)
}

fn fuzz_iterations() -> u64 {
    std::env::var("BH_FUZZ_ITERATIONS").ok().and_then(|s| s.parse().ok()).unwrap_or(40_000)
}

/// Random calls with valid, stale and bad arguments. A crash, a hang, a
/// panic behind the boundary, user data handed back wrong or an undo step
/// freed twice is a finding.
///
/// Environment: BH_FUZZ_SEED (hex), BH_FUZZ_SEEDS (how many seeds, one
/// after the other), BH_FUZZ_ITERATIONS, BH_FUZZ_TRACE=1 (print every
/// call), BH_FUZZ_COUNTS=1 (calls per function).
#[test]
#[ignore = "bug: the fuzzer finds panics behind the boundary (the single tests above name them)"]
fn misuse_fuzzer() {
    let seeds: u64 = std::env::var("BH_FUZZ_SEEDS").ok().and_then(|s| s.parse().ok()).unwrap_or(1);
    let mut problems = BTreeMap::new();
    for i in 0..seeds {
        let done = watchdog(110);
        for (k, v) in fuzz_run(fuzz_seed().wrapping_add(i.wrapping_mul(0x9E37_79B9)), fuzz_iterations(), 45) {
            problems.entry(k).or_insert(v);
        }
        done.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    assert!(problems.is_empty(), "the fuzzer found {} problems:\n{problems:#?}", problems.len());
}
