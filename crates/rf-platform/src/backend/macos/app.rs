//! The application object: launch, the main menu, the app delegate, the
//! wake event and the system appearance.

use std::rc::Rc;
use std::sync::OnceLock;

use rf_objc::encoding::{BOOL, ID, NSUINTEGER, VOID};
use rf_objc::{Bool, CGFloat, Class, ClassBuilder, Id, NIL, NO, NSPoint, NSUInteger, Pool, Sel, YES, class, imp, msg, nsstring, sel};

use super::ffi::*;
use super::{Shared, shared};
use crate::{AppEvent, Appearance, Error};

/// `NSApp`: the shared application object. Safe from any thread once the
/// app exists.
pub fn app() -> Id {
    // SAFETY: a class method that makes or returns the one app object.
    unsafe { msg![Id; class!("NSApplication"), "sharedApplication"] }
}

/// Makes this process a normal Mac app, once: Dock icon, menu bar, our
/// delegate, and a finished launch. Fails off the main thread.
pub fn setup(shared: &Rc<Shared>) -> Result<(), Error> {
    // SAFETY: class methods and messages to the app object, on the main
    // thread (checked first).
    unsafe {
        if !msg![Bool; class!("NSThread"), "isMainThread"].get() {
            return Err(Error("macOS: the platform must be made on the main thread (AppKit only works there)".into()));
        }
        let _pool = Pool::new();
        let app = app();
        // A host app that already set up NSApp keeps its delegate and menu.
        if msg![Id; app, "delegate"].is_null() {
            // A bare binary (not in a .app bundle) is a background process
            // until it says otherwise.
            msg![Bool; app, "setActivationPolicy:", ACTIVATION_REGULAR];
            // The app object does not retain its delegate; ours lives as
            // long as the process.
            msg![(); app, "setDelegate:", rf_objc::new(delegate_class())];
            if msg![Id; app, "mainMenu"].is_null() {
                build_menu(app);
            }
            // No "Show Tab Bar" items: our windows are not document tabs.
            msg![(); class!("NSWindow"), "setAllowsAutomaticWindowTabbing:", NO];
            watch_appearance(msg![Id; app, "delegate"]);
        }
        // `[NSApp run]` finishes the launch (the menu bar and the Dock icon
        // become live). Our delegate stops it at once, so it returns here
        // and the app pumps events itself from now on.
        let running = msg![Id; class!("NSRunningApplication"), "currentApplication"];
        if !msg![Bool; running, "isFinishedLaunching"].get() {
            msg![(); app, "run"];
        }
        shared.appearance.set(read_appearance());
    }
    Ok(())
}

/// Posts an empty event to the app's queue, from any thread. A blocked
/// `nextEventMatchingMask:` returns it; the loop drops it.
pub fn post_wake_event() {
    let _pool = Pool::new();
    // SAFETY: `otherEventWithType:...` makes a plain event object and
    // `postEvent:atStart:` may be called from any thread. Argument types:
    // NSEventType, NSPoint, NSEventModifierFlags, NSTimeInterval, NSInteger,
    // NSGraphicsContext*, short, NSInteger, NSInteger.
    unsafe {
        let event = msg![Id; class!("NSEvent"), "otherEventWithType:location:modifierFlags:timestamp:windowNumber:context:subtype:data1:data2:",
            EVENT_APPLICATION_DEFINED, NSPoint::default(), 0usize, 0.0f64, 0isize, NIL, 0i16, 0isize, 0isize];
        msg![(); app(), "postEvent:atStart:", event, YES];
    }
}

/// Brings the app to the front (a new window should be seen).
pub unsafe fn activate() {
    // SAFETY: main thread. `activate` is macOS 14; before that the older
    // call (deprecated there, still public) does the same.
    unsafe {
        let app = app();
        if rf_objc::responds_to(app, sel!("activate")) {
            msg![(); app, "activate"];
        } else {
            msg![(); app, "activateIgnoringOtherApps:", YES];
        }
    }
}

/// What the system looks like now.
pub unsafe fn read_appearance() -> Appearance {
    // SAFETY: main thread; all calls exist since macOS 10.14.
    unsafe {
        let _pool = Pool::new();
        let names = rf_objc::ns_array(&[NSAppearanceNameAqua, NSAppearanceNameDarkAqua]);
        let best = msg![Id; msg![Id; app(), "effectiveAppearance"], "bestMatchFromAppearancesWithNames:", names];
        let dark = msg![Bool; best, "isEqualToString:", NSAppearanceNameDarkAqua].get();

        // The accent colour is a catalog colour: convert it to sRGB before
        // reading its parts.
        let color = msg![Id; class!("NSColor"), "controlAccentColor"];
        let rgb = msg![Id; color, "colorUsingColorSpace:", msg![Id; class!("NSColorSpace"), "sRGBColorSpace"]];
        let accent = (!rgb.is_null()).then(|| {
            let part = |v: CGFloat| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
            let (r, g, b) = (msg![CGFloat; rgb, "redComponent"], msg![CGFloat; rgb, "greenComponent"], msg![CGFloat; rgb, "blueComponent"]);
            part(msg![CGFloat; rgb, "alphaComponent"]) << 24 | part(r) << 16 | part(g) << 8 | part(b)
        });

        let workspace = msg![Id; class!("NSWorkspace"), "sharedWorkspace"];
        // "Click in the scroll bar to: Jump to the spot" (a public user default)
        let defaults = msg![Id; class!("NSUserDefaults"), "standardUserDefaults"];
        let key = rf_objc::nsstring("AppleScrollerPagingBehavior");
        Appearance {
            dark,
            accent,
            reduced_motion: msg![Bool; workspace, "accessibilityDisplayShouldReduceMotion"].get(),
            high_contrast: msg![Bool; workspace, "accessibilityDisplayShouldIncreaseContrast"].get(),
            reduced_transparency: msg![Bool; workspace, "accessibilityDisplayShouldReduceTransparency"].get(),
            scroll_jump: msg![Bool; defaults, "boolForKey:", key.id()].get(),
            // (Macs have no touch screens)
            pointer: crate::PointerDevices::MOUSE,
        }
    }
}

/// Reads the appearance again and, when it changed, makes every window
/// draw. Called for each system notification (also by the view, when dark
/// mode flips).
pub fn appearance_changed() {
    let shared = shared();
    // SAFETY: called from AppKit callbacks, on the main thread.
    let now = unsafe { read_appearance() };
    if shared.appearance.replace(now) != now {
        crate::backend::trace!("macos: appearance changed: {now:?}");
        shared.redraw_all();
    }
}

/// Asks for the notifications that tell of a new accent colour and of the
/// accessibility display settings. (Dark mode comes through
/// `viewDidChangeEffectiveAppearance` of the views.)
unsafe fn watch_appearance(delegate: Id) {
    // SAFETY: main thread; the delegate lives forever, so the centers may
    // keep their unretained pointer to it.
    unsafe {
        let center = msg![Id; class!("NSNotificationCenter"), "defaultCenter"];
        msg![(); center, "addObserver:selector:name:object:", delegate, sel!("rfAppearanceChanged:"), NSSystemColorsDidChangeNotification, NIL];
        let workspace = msg![Id; msg![Id; class!("NSWorkspace"), "sharedWorkspace"], "notificationCenter"];
        msg![(); workspace, "addObserver:selector:name:object:", delegate, sel!("rfAppearanceChanged:"), NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification, NIL];
        // the system goes to sleep and wakes (Lifecycle::Freeze, Resume)
        msg![(); workspace, "addObserver:selector:name:object:", delegate, sel!("rfWillSleep:"), NSWorkspaceWillSleepNotification, NIL];
        msg![(); workspace, "addObserver:selector:name:object:", delegate, sel!("rfDidWake:"), NSWorkspaceDidWakeNotification, NIL];
    }
}

/// The system goes to sleep: the app is frozen until it wakes.
extern "C" fn will_sleep(_this: Id, _cmd: Sel, _notification: Id) {
    shared().push(crate::Event::Lifecycle { window: crate::WindowId::APP, change: crate::Lifecycle::Freeze });
}

extern "C" fn did_wake(_this: Id, _cmd: Sel, _notification: Id) {
    shared().push(crate::Event::Lifecycle { window: crate::WindowId::APP, change: crate::Lifecycle::Resume });
}

/// The smallest menu bar a Mac app needs: the app menu (About, Hide,
/// Quit), Edit (so Cmd+Z/X/C/V/A reach the window; see the menu actions in
/// `view.rs`) and Window (Minimize, Zoom, full screen).
unsafe fn build_menu(app: Id) {
    // SAFETY: main thread; plain NSMenu building. Menus retain their items
    // and submenus.
    unsafe {
        let name = rf_objc::string_from(msg![Id; msg![Id; class!("NSProcessInfo"), "processInfo"], "processName"]);
        let bar = rf_objc::new(class!("NSMenu"));
        let no_action: Sel = std::ptr::null();

        let submenu = |title: &str| -> Id {
            let item = msg![Id; bar, "addItemWithTitle:action:keyEquivalent:", nsstring("").id(), no_action, nsstring("").id()];
            let menu = msg![Id; msg![Id; class!("NSMenu"), "alloc"], "initWithTitle:", nsstring(title).id()];
            msg![(); item, "setSubmenu:", menu];
            rf_objc::release(menu);
            menu
        };
        let item = |menu: Id, title: &str, action: Sel, key: &str, mods: NSUInteger| {
            let item = msg![Id; menu, "addItemWithTitle:action:keyEquivalent:", nsstring(title).id(), action, nsstring(key).id()];
            if mods != 0 {
                msg![(); item, "setKeyEquivalentModifierMask:", mods];
            }
        };
        let separator = |menu: Id| msg![(); menu, "addItem:", msg![Id; class!("NSMenuItem"), "separatorItem"]];

        let menu = submenu("");
        item(menu, &format!("About {name}"), sel!("orderFrontStandardAboutPanel:"), "", 0);
        separator(menu);
        item(menu, &format!("Hide {name}"), sel!("hide:"), "h", 0);
        item(menu, "Hide Others", sel!("hideOtherApplications:"), "h", MOD_COMMAND | MOD_OPTION);
        item(menu, "Show All", sel!("unhideAllApplications:"), "", 0);
        separator(menu);
        item(menu, &format!("Quit {name}"), sel!("terminate:"), "q", 0);

        // These go to the first responder: our view (see `view.rs`).
        let menu = submenu("Edit");
        item(menu, "Undo", sel!("undo:"), "z", 0);
        item(menu, "Redo", sel!("redo:"), "Z", 0);
        separator(menu);
        item(menu, "Cut", sel!("cut:"), "x", 0);
        item(menu, "Copy", sel!("copy:"), "c", 0);
        item(menu, "Paste", sel!("paste:"), "v", 0);
        item(menu, "Select All", sel!("selectAll:"), "a", 0);

        let menu = submenu("Window");
        item(menu, "Minimize", sel!("performMiniaturize:"), "m", 0);
        item(menu, "Zoom", sel!("performZoom:"), "", 0);
        separator(menu);
        item(menu, "Enter Full Screen", sel!("toggleFullScreen:"), "f", MOD_COMMAND | MOD_CONTROL);
        msg![(); app, "setWindowsMenu:", menu];

        msg![(); app, "setMainMenu:", bar];
        rf_objc::release(bar);
    }
}

/// `RfAppDelegate`, made once.
fn delegate_class() -> Class {
    static CLASS: OnceLock<usize> = OnceLock::new();
    *CLASS.get_or_init(|| {
        // SAFETY: NSObject is a class; each function has the C signature
        // of its selector.
        unsafe {
            let mut b = ClassBuilder::new(c"RfAppDelegate", class!("NSObject")).expect("the class RfAppDelegate exists once");
            b.add_protocol(c"NSApplicationDelegate");
            b.add_method(sel!("applicationDidFinishLaunching:"), imp!(did_finish_launching: extern "C" fn(Id, Sel, Id)), &[VOID, ID]);
            b.add_method(sel!("applicationShouldTerminate:"), imp!(should_terminate: extern "C" fn(Id, Sel, Id) -> NSUInteger), &[NSUINTEGER, ID]);
            b.add_method(sel!("applicationShouldTerminateAfterLastWindowClosed:"), imp!(answer_no: extern "C" fn(Id, Sel, Id) -> Bool), &[BOOL, ID]);
            b.add_method(sel!("applicationSupportsSecureRestorableState:"), imp!(answer_yes: extern "C" fn(Id, Sel, Id) -> Bool), &[BOOL, ID]);
            b.add_method(sel!("applicationDidResignActive:"), imp!(did_resign_active: extern "C" fn(Id, Sel, Id)), &[VOID, ID]);
            b.add_method(sel!("application:openURLs:"), imp!(open_urls: extern "C" fn(Id, Sel, Id, Id)), &[VOID, ID, ID]);
            b.add_method(
                sel!("applicationShouldHandleReopen:hasVisibleWindows:"),
                imp!(should_handle_reopen: extern "C" fn(Id, Sel, Id, Bool) -> Bool),
                &[BOOL, ID, BOOL],
            );
            b.add_method(sel!("rfAppearanceChanged:"), imp!(appearance_notification: extern "C" fn(Id, Sel, Id)), &[VOID, ID]);
            b.add_method(sel!("rfWillSleep:"), imp!(will_sleep: extern "C" fn(Id, Sel, Id)), &[VOID, ID]);
            b.add_method(sel!("rfDidWake:"), imp!(did_wake: extern "C" fn(Id, Sel, Id)), &[VOID, ID]);
            b.register() as usize
        }
    }) as Class
}

/// The launch is done: stop `[NSApp run]` so `setup` goes on. `stop:` only
/// takes effect after the next event, so post one.
extern "C" fn did_finish_launching(_this: Id, _cmd: Sel, _notification: Id) {
    // SAFETY: main thread, inside `[NSApp run]`.
    unsafe { msg![(); app(), "stop:", NIL] };
    post_wake_event();
}

/// Quit (Cmd+Q, the menu, the Dock, log-out): the app decides. Its windows
/// get `CloseRequested` and the quit is cancelled; the app ends its loop
/// when it wants to.
extern "C" fn should_terminate(_this: Id, _cmd: Sel, _sender: Id) -> NSUInteger {
    let shared = shared();
    // first the app as a whole (save now), then each window
    shared.push(crate::Event::Lifecycle { window: crate::WindowId::APP, change: crate::Lifecycle::QuitRequested });
    if shared.close_all() || crate::quit_prevented() { TERMINATE_CANCEL } else { TERMINATE_NOW }
}

extern "C" fn answer_no(_this: Id, _cmd: Sel, _sender: Id) -> Bool {
    NO
}

extern "C" fn answer_yes(_this: Id, _cmd: Sel, _sender: Id) -> Bool {
    YES
}

/// The user went to another app: open menus close.
extern "C" fn did_resign_active(_this: Id, _cmd: Sel, _notification: Id) {
    shared().close_popups_outside(NIL);
}

/// The user opened files with the app (a double click in the Finder, a
/// drop on the Dock icon) or a link with one of the app's URL schemes.
/// `urls` is an `NSArray` of `NSURL`.
extern "C" fn open_urls(_this: Id, _cmd: Sel, _app: Id, urls: Id) {
    // SAFETY: AppKit gives a live NSArray of NSURL.
    let urls: Vec<String> =
        unsafe { rf_objc::array_items(urls).into_iter().map(|url| rf_objc::string_from(msg![Id; url, "absoluteString"])).collect() };
    shared().app_event(AppEvent::OpenUrls(urls));
}

/// The Dock icon was clicked while the app runs. The app decides what to
/// show; AppKit then does its usual part (it brings back a minimized
/// window).
extern "C" fn should_handle_reopen(_this: Id, _cmd: Sel, _app: Id, _has_visible_windows: Bool) -> Bool {
    shared().app_event(AppEvent::Reopen);
    YES
}

extern "C" fn appearance_notification(_this: Id, _cmd: Sel, _notification: Id) {
    appearance_changed();
}
