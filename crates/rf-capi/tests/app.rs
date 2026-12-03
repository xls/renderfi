//! Apps and windows through the C API, on the headless backend: a window
//! that shows a context with widgets, input through the window, app events,
//! the run loop (rfRun and rfPollEvents with rfRenderWindow), the
//! clipboard and file drops. Plus the windowed C example, compiled with the
//! system compiler when there is one.
#![allow(non_snake_case)]

use renderfi_c::generated::*;
use renderfi_c::*;
use rf_platform as pf;
use std::ffi::{c_char, c_void};

fn s(t: &str) -> (*const c_char, usize) {
    (t.as_ptr() as *const c_char, t.len())
}

unsafe fn app() -> RfApp {
    let (name, n) = s("test");
    let info = RfAppCreateInfo {
        sType: RF_STRUCTURE_TYPE_APP_CREATE_INFO,
        pNext: std::ptr::null(),
        apiVersion: RF_HEADER_VERSION,
        name,
        nameLength: n,
        id: std::ptr::null(),
        idLength: 0,
        version: 0,
        renderer: RF_RENDERER_PREFERENCE_AUTO,
        flags: RF_APP_HEADLESS_BIT,
    };
    let mut app: RfApp = std::ptr::null_mut();
    assert_eq!(unsafe { rfCreateApp(&info, &mut app) }, RF_SUCCESS);
    app
}

unsafe fn context(markup: &str) -> RfContext {
    let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 1 };
    let mut ctx: RfContext = std::ptr::null_mut();
    unsafe {
        assert_eq!(rfCreateContext(&ci, &mut ctx), RF_SUCCESS);
        assert_eq!(rfEnableWidgets(ctx), RF_SUCCESS);
        assert_eq!(rfEnableWidgets(ctx), RF_SUCCESS, "a second call does nothing");
        let mut root = 0;
        let (m, n) = s(markup);
        assert_eq!(rfLoadMarkup(ctx, m, n, &mut root), RF_SUCCESS);
        assert_eq!(rfSetRoot(ctx, root), RF_SUCCESS);
    }
    ctx
}

fn window_info(ctx: RfContext, title: &str) -> RfWindowCreateInfo {
    let (t, n) = s(title);
    RfWindowCreateInfo {
        sType: RF_STRUCTURE_TYPE_WINDOW_CREATE_INFO,
        pNext: std::ptr::null(),
        context: ctx,
        title: t,
        titleLength: n,
        width: 300,
        height: 200,
        minWidth: 0,
        minHeight: 0,
        resizable: 1,
        decorations: 1,
        transparent: 0,
        material: RF_WINDOW_MATERIAL_NONE,
        quitOnClose: 1,
        acceptFileDrops: 1,
        parent: std::ptr::null_mut(),
        anchor: RfRect { x: 0.0, y: 0.0, width: 0.0, height: 0.0 },
        grab: 0,
        fullscreen: 0,
        stateKey: std::ptr::null(),
        stateKeyLength: 0,
    }
}

unsafe fn by_id(ctx: RfContext, id: &str) -> RfNode {
    let mut n = 0;
    let (p, l) = s(id);
    assert_eq!(unsafe { rfGetNodeById(ctx, p, l, &mut n) }, RF_SUCCESS);
    n
}

unsafe fn center(ctx: RfContext, node: RfNode) -> (f32, f32) {
    let mut r = RfRect { x: 0.0, y: 0.0, width: 0.0, height: 0.0 };
    assert_eq!(unsafe { rfGetLayout(ctx, node, &mut r) }, RF_SUCCESS);
    (r.x + r.width / 2.0, r.y + r.height / 2.0)
}

unsafe fn click(app: RfApp, win: RfWindow, (x, y): (f32, f32)) {
    for pressed in [true, false] {
        let e = pf::Event::PointerButton { window: pf::WindowId(0), x, y, button: pf::MouseButton::Left, pressed, mods: pf::Modifiers::default() };
        unsafe { test_inject(app, win, e) };
    }
}

/// The names of the queued actions with their event.
unsafe fn actions(ctx: RfContext) -> Vec<(String, RfActionEvent)> {
    let mut out = Vec::new();
    let mut a: RfAction = unsafe { std::mem::zeroed() };
    while unsafe { rfNextAction(ctx, &mut a) } == RF_SUCCESS {
        let name = unsafe { std::slice::from_raw_parts(a.name.cast::<u8>(), a.nameLength) };
        out.push((String::from_utf8_lossy(name).into_owned(), a.event));
    }
    out
}

unsafe fn app_events(app: RfApp) -> Vec<(RfAppEventType, String)> {
    let mut out = Vec::new();
    let mut e: RfAppEvent = unsafe { std::mem::zeroed() };
    while unsafe { rfNextAppEvent(app, &mut e) } == RF_SUCCESS {
        let text = if e.text.is_null() { String::new() } else { String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(e.text.cast::<u8>(), e.textLength) }).into_owned() };
        out.push((e.r#type, text));
    }
    out
}

const MARKUP: &str = r#"<box style="flex-direction: column; gap: 8; padding: 10; width: 300; height: 200">
    <button id="inc" on-click="inc" style="width: 80; height: 30"><text>Add</text></button>
    <text id="count" text="0"/>
    <slider id="vol" max="100" value="0" on-change="vol" style="width: 200"/>
</box>"#;

#[test]
fn a_window_shows_a_context_and_its_input_becomes_actions() {
    unsafe {
        let app = app();
        let ctx = context(MARKUP);
        let mut win: RfWindow = std::ptr::null_mut();
        assert_eq!(rfCreateWindow(app, &window_info(ctx, "Test"), &mut win), RF_SUCCESS);
        // one window per context
        let mut second: RfWindow = std::ptr::null_mut();
        assert_eq!(rfCreateWindow(app, &window_info(ctx, "Again"), &mut second), RF_ERROR_INVALID_ARGUMENT);

        assert_eq!(rfPollEvents(app, 0), RF_SUCCESS);
        let first = app_events(app);
        assert_eq!(first.iter().map(|e| e.0).collect::<Vec<_>>(), [RF_APP_EVENT_RESIZED]);
        assert_eq!(rfRenderWindow(win), RF_SUCCESS, "the first frame draws");
        assert_eq!(rfRenderWindow(win), RF_EMPTY, "an idle window does not draw");
        let (_, w, h) = test_last_frame(win).expect("a frame");
        assert_eq!((w, h), (300, 200));

        let mut state: RfWindowState = std::mem::zeroed();
        assert_eq!(rfGetWindowState(win, &mut state), RF_SUCCESS);
        assert_eq!((state.width, state.height, state.scale, state.visible, state.gpu), (300, 200, 1.0, 1, 0));

        // a click on the button
        click(app, win, center(ctx, by_id(ctx, "inc")));
        assert_eq!(rfPollEvents(app, 0), RF_SUCCESS);
        assert_eq!(actions(ctx), [("inc".to_string(), RF_ACTION_CLICK)]);
        // the app changes the UI; the window draws it
        let (count, (t, n)) = (by_id(ctx, "count"), s("1"));
        let v = RfValue { r#type: RF_VALUE_TYPE_STRING, unit: RF_LENGTH_UNIT_PX, integer: 0, number: [0.0; 4], string: t, stringLength: n };
        let (prop, pn) = s("text");
        assert_eq!(rfSetProperty(ctx, count, rfIntern(ctx, prop, pn), &v), RF_SUCCESS);
        assert_eq!(rfRenderWindow(win), RF_SUCCESS);

        // the slider is a widget: a click on its track changes its value
        let vol = by_id(ctx, "vol");
        let (_, y) = center(ctx, vol);
        click(app, win, (180.0, y));
        assert_eq!(rfPollEvents(app, 0), RF_SUCCESS);
        assert_eq!(actions(ctx), [("vol".to_string(), RF_ACTION_CHANGE)]);
        let mut value: RfValue = std::mem::zeroed();
        let (p, l) = s("value");
        assert_eq!(rfGetProperty(ctx, vol, rfIntern(ctx, p, l), &mut value), RF_SUCCESS);
        assert!(value.number[0] > 50.0, "value {}", value.number[0]);

        // window functions
        assert_eq!(rfSetWindowSize(win, 400, 250), RF_SUCCESS);
        assert_eq!(rfSetWindowFullscreen(win, 1), RF_SUCCESS);
        assert_eq!(rfGetWindowState(win, &mut state), RF_SUCCESS);
        assert_eq!(state.fullscreen, 1);
        assert_eq!(rfSetWindowFullscreen(win, 0), RF_SUCCESS);
        assert_eq!(rfSetWindowVisible(win, 0), RF_SUCCESS);
        let (t, n) = s("Renamed");
        assert_eq!(rfSetWindowTitle(win, t, n), RF_SUCCESS);
        assert_eq!(rfGetWindowState(win, &mut state), RF_SUCCESS);
        assert_eq!((state.width, state.height, state.visible, state.fullscreen), (400, 250, 0, 0));
        assert_eq!(rfPollEvents(app, 0), RF_SUCCESS);
        let resized: Vec<_> = app_events(app).into_iter().filter(|e| e.0 == RF_APP_EVENT_RESIZED).collect();
        assert_eq!(resized.len(), 3, "the size, fullscreen, and back");

        // a close request of a quitOnClose window: the loop ends
        test_inject(app, win, pf::Event::CloseRequested { window: pf::WindowId(0) });
        assert_eq!(rfPollEvents(app, 0), RF_EMPTY);
        assert_eq!(app_events(app).first().map(|e| e.0), Some(RF_APP_EVENT_CLOSE_REQUESTED));

        // destroying the context closes the window; the handle stays until rfDestroyWindow
        rfDestroyContext(ctx);
        assert_eq!(rfRenderWindow(win), RF_ERROR_INVALID_HANDLE);
        rfDestroyWindow(win);
        rfDestroyApp(app);
    }
}

#[test]
fn a_transparent_window_asks_for_a_material() {
    unsafe {
        let app = app();
        let ctx = context(MARKUP);
        let mut win: RfWindow = std::ptr::null_mut();
        // a material that is no value of the enum
        let bad = RfWindowCreateInfo { transparent: 1, material: 99, ..window_info(ctx, "Glass") };
        assert_eq!(rfCreateWindow(app, &bad, &mut win), RF_ERROR_INVALID_ARGUMENT);
        let info = RfWindowCreateInfo { transparent: 1, material: RF_WINDOW_MATERIAL_BLUR, ..window_info(ctx, "Glass") };
        assert_eq!(rfCreateWindow(app, &info, &mut win), RF_SUCCESS);
        let mut state: RfWindowState = std::mem::zeroed();
        assert_eq!(rfGetWindowState(win, &mut state), RF_SUCCESS);
        // the headless window system has no material to give
        assert_eq!((state.transparent, state.material), (1, RF_WINDOW_MATERIAL_NONE));
        assert_eq!(rfSetWindowMaterial(win, RF_WINDOW_MATERIAL_MICA), RF_SUCCESS);
        assert_eq!(rfSetWindowMaterial(win, -1), RF_ERROR_INVALID_ARGUMENT);
        assert_eq!(rfSetWindowMaterial(win, RF_WINDOW_MATERIAL_VIBRANCY + 1), RF_ERROR_INVALID_ARGUMENT);
        assert_eq!(rfGetWindowState(win, &mut state), RF_SUCCESS);
        assert_eq!((state.transparent, state.material), (1, RF_WINDOW_MATERIAL_NONE));
        assert_eq!(rfRenderWindow(win), RF_SUCCESS, "a transparent window draws");
        rfDestroyContext(ctx);
        rfDestroyWindow(win);

        // an opaque window (the default) says so
        let ctx = context(MARKUP);
        assert_eq!(rfCreateWindow(app, &window_info(ctx, "Plain"), &mut win), RF_SUCCESS);
        assert_eq!(rfGetWindowState(win, &mut state), RF_SUCCESS);
        assert_eq!((state.transparent, state.material), (0, RF_WINDOW_MATERIAL_NONE));
        rfDestroyContext(ctx);
        rfDestroyWindow(win);
        rfDestroyApp(app);
    }
}

#[test]
fn the_clipboard_and_file_drops_come_as_app_events() {
    unsafe {
        let app = app();
        let ctx = context(r#"<box style="width: 300; height: 200"><input id="field" text="hello" style="width: 200"/></box>"#);
        let mut win: RfWindow = std::ptr::null_mut();
        assert_eq!(rfCreateWindow(app, &window_info(ctx, "Clipboard"), &mut win), RF_SUCCESS);
        rfPollEvents(app, 0);
        rfRenderWindow(win);
        app_events(app);
        let (t, n) = s("copied");
        assert_eq!(rfSetClipboardText(win, t, n), RF_SUCCESS);
        assert_eq!(rfRequestClipboardText(win), RF_SUCCESS);
        rfPollEvents(app, 0);
        assert_eq!(app_events(app), [(RF_APP_EVENT_CLIPBOARD_TEXT, "copied".to_string())]);

        // Ctrl+A, Ctrl+C in the edited field: the field's text goes to the clipboard
        assert_eq!(rfFocus(ctx, by_id(ctx, "field")), RF_SUCCESS);
        let ctrl = pf::Modifiers { ctrl: true, logo: cfg!(target_os = "macos"), ..Default::default() };
        for c in ['a', 'c'] {
            test_inject(app, win, pf::Event::Key { window: pf::WindowId(0), key: pf::Key::Char(c), pressed: true, repeat: false, mods: ctrl });
        }
        rfPollEvents(app, 0);
        assert_eq!(rfRequestClipboardText(win), RF_SUCCESS);
        rfPollEvents(app, 0);
        assert_eq!(app_events(app), [(RF_APP_EVENT_CLIPBOARD_TEXT, "hello".to_string())]);

        // files dropped where no node takes them
        let w = pf::WindowId(0);
        test_inject(app, win, pf::Event::DragEnter { window: w, x: 250.0, y: 150.0, mimes: vec![pf::mime::URI_LIST.into()] });
        rfPollEvents(app, 0);
        test_inject_drop(app, win, 250.0, 150.0, &pf::MimeData::new().with_paths(&["/tmp/a.txt", "/tmp/b c.png"]));
        rfPollEvents(app, 0);
        assert_eq!(app_events(app), [(RF_APP_EVENT_FILE_DROP, "/tmp/a.txt\n/tmp/b c.png".to_string())]);

        rfDestroyWindow(win);
        rfDestroyContext(ctx);
        rfDestroyApp(app);
    }
}

struct Turns {
    app: RfApp,
    ctx: RfContext,
    turns: u32,
    clicks: u32,
}

unsafe extern "C" fn frame(user: *mut c_void, app: RfApp) -> RfBool32 {
    let t = unsafe { &mut *(user as *mut Turns) };
    assert_eq!(app, t.app);
    t.turns += 1;
    // the loop is not re-entered from the callback
    assert_eq!(unsafe { rfPollEvents(app, 0) }, RF_ERROR_BUSY);
    t.clicks += unsafe { actions(t.ctx) }.iter().filter(|a| a.0 == "inc").count() as u32;
    if t.turns == 1 {
        unsafe { click(app, std::ptr::null_mut(), (0.0, 0.0)) }; // (no window: ignored)
        unsafe { rfWakeApp(app) };
    }
    (t.turns < 3) as RfBool32
}

#[test]
fn rf_run_calls_back_once_per_turn_until_told_to_stop() {
    unsafe {
        let app = app();
        let ctx = context(MARKUP);
        let mut win: RfWindow = std::ptr::null_mut();
        assert_eq!(rfCreateWindow(app, &window_info(ctx, "Run"), &mut win), RF_SUCCESS);
        // a click waits in the queue before the loop starts
        rfPollEvents(app, 0);
        rfRenderWindow(win);
        click(app, win, center(ctx, by_id(ctx, "inc")));
        let mut t = Turns { app, ctx, turns: 0, clicks: 0 };
        // a wake from another thread keeps the headless loop from sleeping forever
        let waker = app as usize;
        let thread = std::thread::spawn(move || {
            for _ in 0..50 {
                std::thread::sleep(std::time::Duration::from_millis(5));
                rfWakeApp(waker as RfApp);
            }
        });
        assert_eq!(rfRun(app, Some(frame), &mut t as *mut Turns as *mut c_void), RF_SUCCESS);
        thread.join().unwrap();
        assert_eq!((t.turns, t.clicks), (3, 1));
        // rfQuit from another thread ends a run
        let quitter = app as usize;
        std::thread::spawn(move || rfQuit(quitter as RfApp)).join().unwrap();
        assert_eq!(rfRun(app, None, std::ptr::null_mut()), RF_SUCCESS);
        rfDestroyApp(app); // destroys the window too
        rfDestroyContext(ctx);
    }
}

#[test]
fn app_functions_check_their_arguments_and_threads() {
    unsafe {
        let mut app: RfApp = std::ptr::null_mut();
        let mut info: RfAppCreateInfo = std::mem::zeroed();
        assert_eq!(rfCreateApp(&info, &mut app), RF_ERROR_INVALID_ARGUMENT, "no sType");
        info.sType = RF_STRUCTURE_TYPE_APP_CREATE_INFO;
        info.apiVersion = RF_HEADER_VERSION + (1 << 12); // the next minor version
        info.flags = RF_APP_HEADLESS_BIT;
        assert_eq!(rfCreateApp(&info, &mut app), RF_ERROR_INCOMPATIBLE_VERSION);
        let app = self::app();
        let a = app as usize;
        let other = std::thread::spawn(move || rfPollEvents(a as RfApp, 0)).join().unwrap();
        assert_eq!(other, RF_ERROR_WRONG_THREAD);
        assert_eq!(rfRenderWindow(std::ptr::null_mut()), RF_ERROR_INVALID_HANDLE);
        rfDestroyApp(app);
    }
}

fn haptic_info(haptic: RfHaptic, delay_ns: u64) -> RfHapticInfo {
    RfHapticInfo { sType: RF_STRUCTURE_TYPE_HAPTIC_INFO, pNext: std::ptr::null(), haptic, delayNs: delay_ns }
}

#[test]
fn a_haptic_can_be_prepared_before_it_plays() {
    unsafe {
        let app = self::app();
        // the headless platform records haptics; it has nothing to get ready
        assert_eq!(rfPrepareHaptic(app, RF_HAPTIC_SELECTION), RF_EMPTY);
        assert_eq!(rfPrepareHaptic(app, RF_HAPTIC_SELECTION), RF_EMPTY, "again: no harm");
        assert_eq!(rfPlayHaptic(app, &haptic_info(RF_HAPTIC_SELECTION, 0)), RF_SUCCESS);
        assert_eq!(rfPrepareHaptic(app, 99), RF_ERROR_INVALID_ARGUMENT);
        assert_eq!(rfPlayHaptic(app, &haptic_info(-1, 0)), RF_ERROR_INVALID_ARGUMENT);
        let wrong = RfHapticInfo { sType: RF_STRUCTURE_TYPE_SCROLL_TO_INFO, ..haptic_info(RF_HAPTIC_LIGHT, 0) };
        assert_eq!(rfPlayHaptic(app, &wrong), RF_ERROR_INVALID_ARGUMENT);
        assert_eq!(rfPlayHaptic(app, std::ptr::null()), RF_ERROR_INVALID_ARGUMENT);
        // a haptic after a delay: the loop plays it then
        assert_eq!(rfPlayHaptic(app, &haptic_info(RF_HAPTIC_HEAVY, 5_000_000)), RF_SUCCESS);
        assert_eq!(rfPrepareHaptic(std::ptr::null_mut(), RF_HAPTIC_LIGHT), RF_ERROR_INVALID_HANDLE);
        rfDestroyApp(app);
    }
}

#[test]
fn rf_share_checks_its_arguments_and_answers_with_an_app_event() {
    unsafe {
        let app = app();
        let mut request = 0u64;
        let (t, n) = s("Look at this");
        let mut info = RfShareInfo {
            sType: RF_STRUCTURE_TYPE_SHARE_INFO,
            pNext: std::ptr::null(),
            title: std::ptr::null(),
            titleLength: 0,
            text: t,
            textLength: n,
            url: std::ptr::null(),
            urlLength: 0,
            files: std::ptr::null(),
            filesLength: 0,
        };
        assert_eq!(rfShare(app, std::ptr::null(), &mut request), RF_ERROR_INVALID_ARGUMENT, "no info");
        assert_eq!(rfShare(app, &info, std::ptr::null_mut()), RF_ERROR_INVALID_ARGUMENT, "no pRequest");
        assert_eq!(rfShare(std::ptr::null_mut(), &info, &mut request), RF_ERROR_INVALID_HANDLE);
        info.sType = RF_STRUCTURE_TYPE_FILE_DIALOG_INFO;
        assert_eq!(rfShare(app, &info, &mut request), RF_ERROR_INVALID_ARGUMENT, "the wrong sType");
        info.sType = RF_STRUCTURE_TYPE_SHARE_INFO;
        let bad = [0xffu8, 0xfe];
        (info.url, info.urlLength) = (bad.as_ptr() as *const c_char, bad.len());
        assert_eq!(rfShare(app, &info, &mut request), RF_ERROR_INVALID_ARGUMENT, "not UTF-8");
        (info.url, info.urlLength) = s("https://example.org");

        // the desktop has no share sheet: the answer is a failure, with the request id
        assert_eq!(rfShare(app, &info, &mut request), RF_SUCCESS);
        assert_ne!(request, 0);
        rfPollEvents(app, 0);
        let mut e: RfAppEvent = std::mem::zeroed();
        assert_eq!(rfNextAppEvent(app, &mut e), RF_SUCCESS);
        if cfg!(any(target_os = "linux", target_os = "macos", windows)) {
            assert_eq!(rfCanShare(), 0);
            assert_eq!((e.r#type, e.request), (RF_APP_EVENT_REQUEST_FAILED, request));
        }
        rfDestroyApp(app);
    }
}

#[test]
fn rf_request_password_answers_with_an_app_event() {
    unsafe {
        let app = app();
        let mut request = 0u64;
        assert_eq!(rfRequestPassword(app, std::ptr::null_mut(), std::ptr::null_mut()), RF_ERROR_INVALID_ARGUMENT, "no pRequest");
        assert_eq!(rfRequestPassword(std::ptr::null_mut(), std::ptr::null_mut(), &mut request), RF_ERROR_INVALID_HANDLE);
        assert_eq!(rfRequestPassword(app, std::ptr::null_mut(), &mut request), RF_SUCCESS);
        assert_ne!(request, 0);
        // Linux and Windows have no password picker: a failure with the request id
        if cfg!(any(target_os = "linux", windows)) {
            assert_eq!(rfCanRequestPassword(), 0);
            rfPollEvents(app, 0);
            let mut e: RfAppEvent = std::mem::zeroed();
            assert_eq!(rfNextAppEvent(app, &mut e), RF_SUCCESS);
            assert_eq!((e.r#type, e.request, e.secretLength), (RF_APP_EVENT_REQUEST_FAILED, request, 0));
        }
        rfDestroyApp(app);
    }
}

/// rfBiometric on the memory store (a fake device with strong biometry
/// whose prompt the user passes): status, set, get, delete, each answered
/// from a worker thread with RF_APP_EVENT_BIOMETRIC. Never the real
/// Keychain.
#[test]
fn rf_biometric_answers_with_app_events() {
    unsafe {
        let app = app();
        let mut info = RfBiometricInfo {
            sType: RF_STRUCTURE_TYPE_BIOMETRIC_INFO,
            pNext: std::ptr::null(),
            op: RF_BIOMETRIC_OP_STATUS,
            store: RF_CREDENTIAL_STORE_MEMORY,
            service: std::ptr::null(),
            serviceLength: 0,
            account: std::ptr::null(),
            accountLength: 0,
            pSecret: std::ptr::null(),
            secretLength: 0,
            reason: std::ptr::null(),
            reasonLength: 0,
            label: std::ptr::null(),
            labelLength: 0,
            accessGroup: std::ptr::null(),
            accessGroupLength: 0,
        };
        let mut request = 0u64;
        assert_eq!(rfBiometric(app, &info, &mut request), RF_ERROR_INVALID_ARGUMENT, "no service");
        (info.service, info.serviceLength) = s("org.example.capi-biometric");
        (info.account, info.accountLength) = s("ada");
        assert_eq!(rfBiometric(app, std::ptr::null(), &mut request), RF_ERROR_INVALID_ARGUMENT, "no info");
        assert_eq!(rfBiometric(app, &info, std::ptr::null_mut()), RF_ERROR_INVALID_ARGUMENT, "no pRequest");
        assert_eq!(rfBiometric(std::ptr::null_mut(), &info, &mut request), RF_ERROR_INVALID_HANDLE);
        info.op = RF_BIOMETRIC_OP_GET;
        assert_eq!(rfBiometric(app, &info, &mut request), RF_ERROR_INVALID_ARGUMENT, "a get without a reason");
        info.op = 9;
        assert_eq!(rfBiometric(app, &info, &mut request), RF_ERROR_INVALID_ARGUMENT, "an unknown op");

        // runs one request and waits for its answer
        let run = |info: &RfBiometricInfo| -> (RfAppEventType, RfBiometricResult, RfBiometry, RfBool32, Vec<u8>) {
            let mut request = 0u64;
            assert_eq!(rfBiometric(app, info, &mut request), RF_SUCCESS);
            for _ in 0..500 {
                rfPollEvents(app, 10_000_000);
                let mut e: RfAppEvent = std::mem::zeroed();
                while rfNextAppEvent(app, &mut e) == RF_SUCCESS {
                    if e.request == request {
                        let secret = if e.secret.is_null() { Vec::new() } else { std::slice::from_raw_parts(e.secret.cast::<u8>(), e.secretLength).to_vec() };
                        return (e.r#type, e.biometric, e.biometry, e.saved, secret);
                    }
                }
            }
            panic!("no answer for request {request}");
        };
        info.op = RF_BIOMETRIC_OP_STATUS;
        assert_eq!(run(&info), (RF_APP_EVENT_BIOMETRIC, RF_BIOMETRIC_RESULT_STATUS, RF_BIOMETRY_STRONG, 0, vec![]));
        info.op = RF_BIOMETRIC_OP_SET;
        (info.pSecret, info.secretLength) = (b"token".as_ptr(), 5);
        assert_eq!(run(&info).1, RF_BIOMETRIC_RESULT_SAVED);
        (info.pSecret, info.secretLength) = (std::ptr::null(), 0);
        info.op = RF_BIOMETRIC_OP_STATUS;
        assert_eq!(run(&info), (RF_APP_EVENT_BIOMETRIC, RF_BIOMETRIC_RESULT_STATUS, RF_BIOMETRY_STRONG, 1, vec![]));
        info.op = RF_BIOMETRIC_OP_GET;
        (info.reason, info.reasonLength) = s("Sign in");
        assert_eq!(run(&info), (RF_APP_EVENT_BIOMETRIC, RF_BIOMETRIC_RESULT_SECRET, RF_BIOMETRY_NONE, 0, b"token".to_vec()));
        info.op = RF_BIOMETRIC_OP_DELETE;
        assert_eq!(run(&info).1, RF_BIOMETRIC_RESULT_DELETED);
        assert_eq!(run(&info).1, RF_BIOMETRIC_RESULT_MISSING, "gone already");
        info.op = RF_BIOMETRIC_OP_GET;
        assert_eq!(run(&info).1, RF_BIOMETRIC_RESULT_MISSING);

        // the system's store on Linux and Windows: no biometry, a set fails
        if cfg!(any(target_os = "linux", windows)) {
            info.store = RF_CREDENTIAL_STORE_SYSTEM;
            info.op = RF_BIOMETRIC_OP_STATUS;
            assert_eq!(run(&info), (RF_APP_EVENT_BIOMETRIC, RF_BIOMETRIC_RESULT_STATUS, RF_BIOMETRY_NONE, 0, vec![]));
            info.op = RF_BIOMETRIC_OP_SET;
            assert_eq!(run(&info).0, RF_APP_EVENT_REQUEST_FAILED);
        }
        rfDestroyApp(app);
    }
}

/// The credential functions on the memory store: the same calls as on the
/// system's store, without touching it.
#[test]
fn credentials_are_set_read_listed_and_removed() {
    unsafe {
        let mut info = RfCredentialInfo {
            sType: RF_STRUCTURE_TYPE_CREDENTIAL_INFO,
            pNext: std::ptr::null(),
            store: RF_CREDENTIAL_STORE_MEMORY,
            kind: RF_CREDENTIAL_KIND_WEB,
            service: std::ptr::null(),
            serviceLength: 0,
            account: std::ptr::null(),
            accountLength: 0,
            label: std::ptr::null(),
            labelLength: 0,
            accessGroup: std::ptr::null(),
            accessGroupLength: 0,
        };
        let (mut secret, mut len) = (std::ptr::null::<u8>(), 0usize);
        let (mut list, mut list_len) = (std::ptr::null::<c_char>(), 0usize);
        let text = |p: *const c_char, n: usize| std::str::from_utf8(std::slice::from_raw_parts(p.cast::<u8>(), n)).unwrap().to_string();

        assert_eq!(rfSetCredential(&info, b"x".as_ptr(), 1), RF_ERROR_INVALID_ARGUMENT, "no service");
        assert_eq!(rfSetCredential(std::ptr::null(), b"x".as_ptr(), 1), RF_ERROR_INVALID_ARGUMENT, "no info");
        (info.service, info.serviceLength) = s("example.com");
        info.sType = RF_STRUCTURE_TYPE_SHARE_INFO;
        assert_eq!(rfSetCredential(&info, b"x".as_ptr(), 1), RF_ERROR_INVALID_ARGUMENT, "the wrong sType");
        info.sType = RF_STRUCTURE_TYPE_CREDENTIAL_INFO;
        info.store = 7;
        assert_eq!(rfSetCredential(&info, b"x".as_ptr(), 1), RF_ERROR_INVALID_ARGUMENT, "an unknown store");
        info.store = RF_CREDENTIAL_STORE_MEMORY;

        assert_eq!(rfListCredentials(&info, &mut list, &mut list_len), RF_SUCCESS);
        assert_eq!(list_len, 0, "nothing yet");
        (info.account, info.accountLength) = s("ada");
        assert_eq!(rfGetCredential(&info, &mut secret, &mut len), RF_EMPTY);
        assert_eq!(rfSetCredential(&info, b"hunter2".as_ptr(), 7), RF_SUCCESS);
        (info.account, info.accountLength) = s("bob");
        assert_eq!(rfSetCredential(&info, b"pw".as_ptr(), 2), RF_SUCCESS);
        (info.account, info.accountLength) = s("ada");
        assert_eq!(rfGetCredential(&info, &mut secret, &mut len), RF_SUCCESS);
        assert_eq!(std::slice::from_raw_parts(secret, len), b"hunter2");
        assert_eq!(rfListCredentials(&info, &mut list, &mut list_len), RF_SUCCESS);
        assert_eq!(text(list, list_len), "ada\nbob");

        assert_eq!(rfRemoveCredential(&info), RF_SUCCESS);
        assert_eq!(rfRemoveCredential(&info), RF_EMPTY, "gone already");
        assert_eq!(rfGetCredential(&info, &mut secret, &mut len), RF_EMPTY);
        assert_eq!(len, 0);
        assert_eq!(rfListCredentials(&info, &mut list, &mut list_len), RF_SUCCESS);
        assert_eq!(text(list, list_len), "bob");
        (info.account, info.accountLength) = s("bob");
        assert_eq!(rfRemoveCredential(&info), RF_SUCCESS);
    }
}

/// examples/c/window.c, built with the system C compiler against the static
/// library, runs on the headless backend until RF_AUTOCLOSE_MS. Skipped
/// without a compiler or without the static library (a debug build).
#[test]
fn the_windowed_c_example_runs_headless() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = std::env::var("CARGO_TARGET_DIR").map(std::path::PathBuf::from).unwrap_or_else(|_| root.join("target"));
    let profile = if cfg!(debug_assertions) { "debug" } else { "release" };
    let lib = target.join(profile).join("librenderfi_c.a");
    if !lib.exists() || cfg!(windows) {
        eprintln!("skipped: no {}", lib.display());
        return;
    }
    let out = std::env::temp_dir().join(format!("rf-window-c-{}", std::process::id()));
    let cc = std::env::var("CC").unwrap_or_else(|_| "cc".into());
    let mut cmd = std::process::Command::new(&cc);
    cmd.args(["-std=c11", "-Wall", "-Wextra", "-Werror", "-O1"]).arg(format!("-I{}", root.join("include").display())).arg(root.join("examples/c/window.c")).arg(&lib);
    cmd.args(["-lpthread", "-ldl", "-lm", "-o"]).arg(&out);
    if cfg!(target_os = "macos") {
        cmd.args(["-framework", "AppKit", "-framework", "Metal", "-framework", "QuartzCore"]);
    }
    let built = match cmd.output() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("skipped: no C compiler ({cc}: {e})");
            return;
        }
    };
    assert!(built.status.success(), "window.c does not build:\n{}", String::from_utf8_lossy(&built.stderr));
    let run = std::process::Command::new(&out).env("RF_PLATFORM", "headless").env("RF_AUTOCLOSE_MS", "300").output().unwrap();
    let _ = std::fs::remove_file(&out);
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert!(run.status.success(), "window.c failed:\n{stdout}{}", String::from_utf8_lossy(&run.stderr));
    assert!(stdout.contains("window open"), "{stdout}");
}

/// rfInstallTools: one call, and the run loop (rfPollEvents and
/// rfRenderWindow) gives the tools their keys and draws them.
#[cfg(feature = "tools")]
#[test]
fn installed_tools_work_in_the_c_run_loop() {
    unsafe {
        let app = app();
        let ctx = context(MARKUP);
        let bad = RfToolsInfo { sType: RF_STRUCTURE_TYPE_APP_EVENT, pNext: std::ptr::null(), flags: 0, protocol: RF_INSPECT_PROTOCOL_OFF, appName: std::ptr::null(), appNameLength: 0 };
        assert_eq!(rfInstallTools(ctx, &bad), RF_ERROR_INVALID_ARGUMENT);
        let (name, n) = s("c-test");
        let info = RfToolsInfo { sType: RF_STRUCTURE_TYPE_TOOLS_INFO, pNext: std::ptr::null(), flags: RF_TOOL_PROFILER_BIT, protocol: RF_INSPECT_PROTOCOL_OFF, appName: name, appNameLength: n };
        assert_eq!(rfInstallTools(ctx, &info), RF_SUCCESS);
        let mut win: RfWindow = std::ptr::null_mut();
        assert_eq!(rfCreateWindow(app, &window_info(ctx, "Tools"), &mut win), RF_SUCCESS);
        assert_eq!(rfPollEvents(app, 0), RF_SUCCESS);
        assert_eq!(rfRenderWindow(win), RF_SUCCESS);
        let (before, _, _) = test_last_frame(win).expect("a frame");
        // Ctrl+Shift+P: the profiler over the window; the key is not the app's
        let mods = pf::Modifiers { ctrl: true, shift: true, ..Default::default() };
        test_inject(app, win, pf::Event::Key { window: pf::WindowId(0), key: pf::Key::Char('P'), pressed: true, repeat: false, mods });
        for _ in 0..3 {
            assert_eq!(rfPollEvents(app, 0), RF_SUCCESS);
            rfRenderWindow(win);
        }
        let (after, _, _) = test_last_frame(win).expect("a frame");
        assert_ne!(before, after, "the profiler is drawn over the window");
        assert!(actions(ctx).is_empty());
        rfDestroyWindow(win);
        rfDestroyContext(ctx);
        rfDestroyApp(app);
    }
}

unsafe fn lifecycle_events(app: RfApp) -> Vec<(RfLifecycle, bool)> {
    let mut out = Vec::new();
    let mut e: RfAppEvent = unsafe { std::mem::zeroed() };
    while unsafe { rfNextAppEvent(app, &mut e) } == RF_SUCCESS {
        if e.r#type == RF_APP_EVENT_LIFECYCLE {
            out.push((e.lifecycle, e.window.is_null()));
        }
    }
    out
}

#[test]
fn lifecycle_events_reach_the_app_and_hidden_windows_stop_drawing() {
    unsafe {
        let app = app();
        let ctx = context(MARKUP);
        let mut win: RfWindow = std::ptr::null_mut();
        assert_eq!(rfCreateWindow(app, &window_info(ctx, "Life"), &mut win), RF_SUCCESS);
        assert_eq!(rfPollEvents(app, 0), RF_SUCCESS);
        assert_eq!(rfRenderWindow(win), RF_SUCCESS);
        // minimized: the window is told, draws nothing, and says it is not shown
        test_inject(app, win, pf::Event::Lifecycle { window: pf::WindowId(0), change: pf::Lifecycle::Hidden });
        assert_eq!(rfPollEvents(app, 0), RF_SUCCESS);
        assert_eq!(lifecycle_events(app), [(RF_LIFECYCLE_HIDDEN, false)]);
        let mut state: RfWindowState = std::mem::zeroed();
        assert_eq!(rfGetWindowState(win, &mut state), RF_SUCCESS);
        assert_eq!(state.shown, 0);
        let (t, n) = s("2");
        let v = RfValue { r#type: RF_VALUE_TYPE_STRING, unit: RF_LENGTH_UNIT_PX, integer: 0, number: [0.0; 4], string: t, stringLength: n };
        let (prop, pn) = s("text");
        assert_eq!(rfSetProperty(ctx, by_id(ctx, "count"), rfIntern(ctx, prop, pn), &v), RF_SUCCESS);
        assert_eq!(rfRenderWindow(win), RF_EMPTY, "a hidden window drew");
        // the app as a whole: no window named
        test_inject(app, win, pf::Event::Lifecycle { window: pf::WindowId(0), change: pf::Lifecycle::Offline });
        assert_eq!(rfPollEvents(app, 0), RF_SUCCESS);
        assert_eq!(lifecycle_events(app), [(RF_LIFECYCLE_OFFLINE, true)]);
        // shown again: one catch-up frame
        test_inject(app, win, pf::Event::Lifecycle { window: pf::WindowId(0), change: pf::Lifecycle::Shown });
        assert_eq!(rfPollEvents(app, 0), RF_SUCCESS);
        assert_eq!(rfRenderWindow(win), RF_SUCCESS);
        // a quit with unsaved work is refused, and the app hears of it
        assert_eq!(rfSetPreventQuit(app, 1), RF_SUCCESS);
        assert!(!test_system_quit(app));
        assert_eq!(rfPollEvents(app, 0), RF_SUCCESS);
        assert_eq!(lifecycle_events(app), [(RF_LIFECYCLE_SHOWN, false), (RF_LIFECYCLE_QUIT_REQUESTED, true)]);
        assert_eq!(rfSetPreventQuit(app, 0), RF_SUCCESS);
        rfDestroyWindow(win);
        rfDestroyContext(ctx);
        rfDestroyApp(app);
    }
}

#[test]
fn windows_with_a_state_key_come_back_where_they_were() {
    let dir = std::env::temp_dir().join(format!("rf-capi-saved-{}", std::process::id()));
    let path = dir.join("saved-state.txt").to_string_lossy().into_owned();
    let open_state = |app: RfApp| {
        let (p, n) = s(&path);
        let info = RfSavedStateInfo { sType: RF_STRUCTURE_TYPE_SAVED_STATE_INFO, pNext: std::ptr::null(), folder: std::ptr::null(), folderLength: 0, path: p, pathLength: n, autosaveMs: 0 };
        assert_eq!(unsafe { rfOpenSavedState(app, &info) }, RF_SUCCESS);
    };
    let screens = vec![
        pf::Monitor { name: "left".into(), x: 0, y: 0, width: 1920, height: 1080, logical_size: (1920, 1080), scale: 1.0, primary: true },
        pf::Monitor { name: "right".into(), x: 1920, y: 0, width: 1920, height: 1080, logical_size: (1920, 1080), scale: 1.0, primary: false },
    ];
    unsafe {
        let app = app();
        test_inject_monitors(app, screens.clone());
        // no saved state yet: values cannot be kept
        let (k, kn) = s("dock.main");
        let (v, vn) = s("row([a] [b])");
        assert_eq!(rfSetSavedValue(app, k, kn, v, vn), RF_ERROR_INVALID_ARGUMENT);
        open_state(app);
        let ctx = context(MARKUP);
        let (key, keyn) = s("main");
        let info = RfWindowCreateInfo { stateKey: key, stateKeyLength: keyn, ..window_info(ctx, "Kept") };
        let mut win: RfWindow = std::ptr::null_mut();
        assert_eq!(rfCreateWindow(app, &info, &mut win), RF_SUCCESS);
        assert_eq!(rfSetWindowSize(win, 500, 400), RF_SUCCESS);
        assert_eq!(rfSetWindowPosition(win, 2100, 50), RF_SUCCESS);
        assert_eq!(rfPollEvents(app, 0), RF_SUCCESS);
        assert_eq!(rfSetWindowMaximized(win, 1), RF_SUCCESS);
        assert_eq!(rfPollEvents(app, 0), RF_SUCCESS);
        assert_eq!(rfSetSavedValue(app, k, kn, v, vn), RF_SUCCESS);
        assert_eq!(rfSaveState(app), RF_SUCCESS);
        let (mut p, mut n) = (std::ptr::null(), 0);
        assert_eq!(rfGetSavedValue(app, key, keyn, &mut p, &mut n), RF_EMPTY, "window places are under window.<key>");
        let (wk, wkn) = s("window.main");
        assert_eq!(rfGetSavedValue(app, wk, wkn, &mut p, &mut n), RF_SUCCESS);
        let text = String::from_utf8_lossy(std::slice::from_raw_parts(p.cast::<u8>(), n)).into_owned();
        assert_eq!(text, "500x400 at 2100,50 maximized on right");
        rfDestroyWindow(win);
        rfDestroyContext(ctx);
        rfDestroyApp(app);
    }
    unsafe {
        // the next start, with the right screen unplugged
        let app = app();
        test_inject_monitors(app, screens[..1].to_vec());
        open_state(app);
        let ctx = context(MARKUP);
        let (key, keyn) = s("main");
        let info = RfWindowCreateInfo { stateKey: key, stateKeyLength: keyn, ..window_info(ctx, "Kept") };
        let mut win: RfWindow = std::ptr::null_mut();
        assert_eq!(rfCreateWindow(app, &info, &mut win), RF_SUCCESS);
        let mut state: RfWindowState = std::mem::zeroed();
        assert_eq!(rfGetWindowState(win, &mut state), RF_SUCCESS);
        assert_eq!((state.x, state.y, state.maximized), ((1920 - 500) / 2, (1080 - 400) / 2, 1));
        let (k, kn) = s("dock.main");
        let (mut p, mut n) = (std::ptr::null(), 0);
        assert_eq!(rfGetSavedValue(app, k, kn, &mut p, &mut n), RF_SUCCESS);
        assert_eq!(std::slice::from_raw_parts(p.cast::<u8>(), n), b"row([a] [b])");
        rfDestroyWindow(win);
        rfDestroyContext(ctx);
        rfDestroyApp(app);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
