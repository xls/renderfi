//! The classes the iOS backend makes at run time, and their callbacks:
//!
//! - `RfAppDelegate`: the app delegate. It gives each scene the
//!   configuration with `RfSceneDelegate`, and tells memory warnings and
//!   the end of the app.
//! - `RfSceneDelegate`: keeps the `UIWindowScene`, starts the app's code
//!   (`rfStart`), and tells foreground, background and focus.
//! - `RfViewController`: the window's root view controller. It takes the
//!   hardware keys while no text field has focus, hides the status bar and
//!   the home bar in full screen, and follows the keyboard's frame.
//! - `RfView`: the view that shows the frames. Touches, the display link,
//!   size, safe area and appearance changes, and text input
//!   (`UIKeyInput`) while a text field has focus. It is also the delegate
//!   of the hidden text fields of autofill (fields.rs).

use std::ffi::{CStr, c_void};
use std::rc::Rc;
use std::sync::OnceLock;

use rf_objc::encoding::{BOOL, ID, NSINTEGER, NSUINTEGER, VOID};
use rf_objc::{Bool, Class, ClassBuilder, Id, NIL, NO, NSInteger, NSPoint, NSRect, NSUInteger, Pool, Sel, YES, array_items, class, imp, msg, msg_stret, msg_super, sel, string_from};

use super::ffi::*;
use super::{WindowState, fields, shared, trace};
use crate::keycode::{char_key, hid_key};
use crate::{AppEvent, Event, Key, Lifecycle, Modifiers, MouseButton, PointerKind};

/// The ivar of the view and of the view controller with the window's state.
const STATE: &CStr = c"rf_state";

/// Makes the classes. Once, before `UIApplicationMain`.
pub fn register_classes() {
    app_delegate_class();
    scene_delegate_class();
    controller_class();
    view_class();
}

/// Hangs the state on the view and the controller (one `Rc` each).
pub unsafe fn attach(st: &Rc<WindowState>) {
    // SAFETY: a live RfView and RfViewController, which have the ivar.
    unsafe {
        rf_objc::set_ivar(st.view, STATE, Rc::into_raw(st.clone()) as *mut c_void);
        rf_objc::set_ivar(st.controller, STATE, Rc::into_raw(st.clone()) as *mut c_void);
    }
}

/// Cuts the view and the controller loose from the state: later
/// callbacks do nothing.
pub unsafe fn detach(st: &WindowState) {
    // SAFETY: the ivars hold null or the pointers made in `attach`.
    unsafe {
        msg![(); msg![Id; class!("NSNotificationCenter"), "defaultCenter"], "removeObserver:", st.controller];
        for obj in [st.view, st.controller] {
            let p = rf_objc::get_ivar(obj, STATE) as *const WindowState;
            rf_objc::set_ivar(obj, STATE, std::ptr::null_mut());
            if !p.is_null() {
                drop(Rc::from_raw(p));
            }
        }
    }
}

/// The state of the window that `this` (the view or the controller)
/// belongs to. The `Rc` keeps it alive for the length of the callback.
fn state(this: Id) -> Option<Rc<WindowState>> {
    // SAFETY: UIKit calls our methods with a live object of our class. The
    // ivar holds null or a pointer from `Rc::into_raw` that `detach` has
    // not taken back yet.
    unsafe {
        let p = rf_objc::get_ivar(this, STATE) as *const WindowState;
        if p.is_null() {
            return None;
        }
        Rc::increment_strong_count(p);
        Some(Rc::from_raw(p))
    }
}

/// Follows the keyboard's frame and the accessibility settings.
pub unsafe fn observe(st: &WindowState) {
    // SAFETY: main thread; the controller lives until `detach` removes it.
    unsafe {
        let center = msg![Id; class!("NSNotificationCenter"), "defaultCenter"];
        let add = |name: Id, selector: Sel| msg![(); center, "addObserver:selector:name:object:", st.controller, selector, name, NIL];
        add(UIKeyboardWillChangeFrameNotification, sel!("rfKeyboard:"));
        add(UIKeyboardWillHideNotification, sel!("rfKeyboardHides:"));
        add(UITextFieldTextDidChangeNotification, sel!("rfFieldText:"));
        add(UIAccessibilityReduceMotionStatusDidChangeNotification, sel!("rfAppearance:"));
        add(UIAccessibilityDarkerSystemColorsStatusDidChangeNotification, sel!("rfAppearance:"));
        add(UIAccessibilityReduceTransparencyStatusDidChangeNotification, sel!("rfAppearance:"));
    }
}

type Plain = extern "C" fn(Id, Sel);
type WithId = extern "C" fn(Id, Sel, Id);
type WithTwo = extern "C" fn(Id, Sel, Id, Id);
type Flag = extern "C" fn(Id, Sel) -> Bool;
type Number = extern "C" fn(Id, Sel) -> NSInteger;

fn build(name: &CStr, superclass: Class, f: impl FnOnce(&mut ClassBuilder)) -> Class {
    // SAFETY: the superclass is a UIKit class.
    let mut b = unsafe { ClassBuilder::new(name, superclass) }.expect("our classes are made once");
    f(&mut b);
    b.register()
}

// ---------------------------------------------------------------------------
// The app delegate
// ---------------------------------------------------------------------------

fn app_delegate_class() -> Class {
    static CLASS: OnceLock<usize> = OnceLock::new();
    *CLASS.get_or_init(|| {
        build(c"RfAppDelegate", class!("UIResponder"), |b| {
            b.add_protocol(c"UIApplicationDelegate");
            // SAFETY: each function has the C signature of its selector.
            unsafe {
                b.add_method(sel!("application:didFinishLaunchingWithOptions:"), imp!(did_finish: extern "C" fn(Id, Sel, Id, Id) -> Bool), &[BOOL, ID, ID]);
                b.add_method(
                    sel!("application:configurationForConnectingSceneSession:options:"),
                    imp!(scene_configuration: extern "C" fn(Id, Sel, Id, Id, Id) -> Id),
                    &[ID, ID, ID, ID],
                );
                b.add_method(sel!("applicationDidReceiveMemoryWarning:"), imp!(memory_warning: WithId), &[VOID, ID]);
                b.add_method(sel!("applicationWillTerminate:"), imp!(will_terminate: WithId), &[VOID, ID]);
            }
        }) as usize
    }) as Class
}

extern "C" fn did_finish(_this: Id, _cmd: Sel, _app: Id, _options: Id) -> Bool {
    trace!("ios: the app finished launching");
    YES
}

/// Every scene gets our scene delegate. UIKit asks only when the
/// Info.plist's scene manifest names no configuration; the one
/// `scripts/build_ios.sh` writes names `RfSceneDelegate`, so this is the
/// fallback for other Info.plists.
extern "C" fn scene_configuration(_this: Id, _cmd: Sel, _app: Id, session: Id, _options: Id) -> Id {
    trace!("ios: a scene session connects: our scene delegate takes it");
    // SAFETY: main thread; UIKit gives a live session. The configuration
    // is autoreleased, as UIKit expects.
    unsafe {
        let role = msg![Id; session, "role"];
        let config = msg![Id; msg![Id; class!("UISceneConfiguration"), "alloc"], "initWithName:sessionRole:", rf_objc::nsstring("Default").id(), role];
        msg![(); config, "setDelegateClass:", scene_delegate_class()];
        msg![Id; config, "autorelease"]
    }
}

extern "C" fn memory_warning(_this: Id, _cmd: Sel, _app: Id) {
    shared().app_lifecycle(Lifecycle::LowMemory);
}

extern "C" fn will_terminate(_this: Id, _cmd: Sel, _app: Id) {
    shared().app_lifecycle(Lifecycle::QuitRequested);
}

// ---------------------------------------------------------------------------
// The scene delegate
// ---------------------------------------------------------------------------

fn scene_delegate_class() -> Class {
    static CLASS: OnceLock<usize> = OnceLock::new();
    *CLASS.get_or_init(|| {
        build(c"RfSceneDelegate", class!("UIResponder"), |b| {
            b.add_protocol(c"UIWindowSceneDelegate");
            // SAFETY: each function has the C signature of its selector.
            unsafe {
                b.add_method(sel!("scene:willConnectToSession:options:"), imp!(scene_connects: extern "C" fn(Id, Sel, Id, Id, Id)), &[VOID, ID, ID, ID]);
                b.add_method(sel!("sceneDidDisconnect:"), imp!(scene_gone: WithId), &[VOID, ID]);
                b.add_method(sel!("sceneDidBecomeActive:"), imp!(scene_active: WithId), &[VOID, ID]);
                b.add_method(sel!("sceneWillResignActive:"), imp!(scene_inactive: WithId), &[VOID, ID]);
                b.add_method(sel!("sceneWillEnterForeground:"), imp!(scene_foreground: WithId), &[VOID, ID]);
                b.add_method(sel!("sceneDidEnterBackground:"), imp!(scene_background: WithId), &[VOID, ID]);
                b.add_method(sel!("scene:openURLContexts:"), imp!(scene_open_urls: WithTwo), &[VOID, ID, ID]);
                // UIWindowSceneDelegate's `window` property: we keep the
                // window ourselves
                b.add_method(sel!("window"), imp!(no_window: extern "C" fn(Id, Sel) -> Id), &[ID]);
                b.add_method(sel!("setWindow:"), imp!(ignore_id: WithId), &[VOID, ID]);
                b.add_method(sel!("rfStart"), imp!(start: Plain), &[VOID]);
            }
        }) as usize
    }) as Class
}

extern "C" fn scene_connects(this: Id, _cmd: Sel, scene: Id, _session: Id, options: Id) {
    trace!("ios: the window scene connects");
    let sh = shared();
    // SAFETY: main thread; UIKit gives live objects. The scene is retained
    // for the life of the process.
    unsafe {
        if sh.scene.get().is_null() {
            sh.scene.set(rf_objc::retain(scene));
        }
        open_url_contexts(msg![Id; options, "URLContexts"]);
        // The app's code runs from the run loop, after this callback: UIKit
        // finishes the connection first. (A timer, not a block of the main
        // queue: blocks of the main queue do not run while the app's loop
        // runs inside one.)
        msg![(); this, "performSelector:withObject:afterDelay:", sel!("rfStart"), NIL, 0.0f64];
    }
}

extern "C" fn start(_this: Id, _cmd: Sel) {
    shared().start_main();
}

extern "C" fn scene_gone(_this: Id, _cmd: Sel, _scene: Id) {
    let sh = shared();
    for w in sh.windows() {
        sh.push(Event::CloseRequested { window: w.id });
    }
}

extern "C" fn scene_active(_this: Id, _cmd: Sel, _scene: Id) {
    focus(true);
}

extern "C" fn scene_inactive(_this: Id, _cmd: Sel, _scene: Id) {
    focus(false);
}

fn focus(focused: bool) {
    let sh = shared();
    for w in sh.windows() {
        sh.push(Event::Focused { window: w.id, focused });
    }
}

extern "C" fn scene_foreground(_this: Id, _cmd: Sel, _scene: Id) {
    let sh = shared();
    sh.set_foreground(true);
    sh.read_appearance();
}

extern "C" fn scene_background(_this: Id, _cmd: Sel, _scene: Id) {
    shared().set_foreground(false);
}

extern "C" fn scene_open_urls(_this: Id, _cmd: Sel, _scene: Id, contexts: Id) {
    // SAFETY: main thread; UIKit gives a live set.
    unsafe { open_url_contexts(contexts) };
}

/// Links with the app's scheme and files the user opened with the app:
/// `AppEvent::Open`, as on macOS.
unsafe fn open_url_contexts(contexts: Id) {
    if contexts.is_null() {
        return;
    }
    // SAFETY: a live NSSet of UIOpenURLContext.
    let urls: Vec<String> = unsafe {
        array_items(msg![Id; contexts, "allObjects"]).into_iter().map(|c| string_from(msg![Id; msg![Id; c, "URL"], "absoluteString"])).collect()
    };
    if !urls.is_empty() {
        shared().app_event(AppEvent::OpenUrls(urls));
    }
}

extern "C" fn no_window(_this: Id, _cmd: Sel) -> Id {
    NIL
}

extern "C" fn ignore_id(_this: Id, _cmd: Sel, _arg: Id) {}

// ---------------------------------------------------------------------------
// The view controller
// ---------------------------------------------------------------------------

pub fn controller_class() -> Class {
    static CLASS: OnceLock<usize> = OnceLock::new();
    *CLASS.get_or_init(|| {
        build(c"RfViewController", class!("UIViewController"), |b| {
            b.add_pointer_ivar(STATE);
            // SAFETY: each function has the C signature of its selector.
            unsafe {
                b.add_method(sel!("canBecomeFirstResponder"), imp!(answer_yes: Flag), &[BOOL]);
                add_press_methods(b, imp!(controller_presses: WithTwo));
                b.add_method(sel!("prefersStatusBarHidden"), imp!(full_screen: Flag), &[BOOL]);
                b.add_method(sel!("prefersHomeIndicatorAutoHidden"), imp!(full_screen: Flag), &[BOOL]);
                b.add_method(sel!("preferredScreenEdgesDeferringSystemGestures"), imp!(deferred_edges: extern "C" fn(Id, Sel) -> NSUInteger), &[NSUINTEGER]);
                b.add_method(sel!("rfKeyboard:"), imp!(keyboard_changes: WithId), &[VOID, ID]);
                b.add_method(sel!("rfKeyboardHides:"), imp!(keyboard_hides: WithId), &[VOID, ID]);
                b.add_method(sel!("rfFieldText:"), imp!(field_changed: WithId), &[VOID, ID]);
                b.add_method(sel!("rfAppearance:"), imp!(appearance_changes: WithId), &[VOID, ID]);
            }
        }) as usize
    }) as Class
}

extern "C" fn answer_yes(_this: Id, _cmd: Sel) -> Bool {
    YES
}

extern "C" fn answer_no(_this: Id, _cmd: Sel) -> Bool {
    NO
}

extern "C" fn full_screen(this: Id, _cmd: Sel) -> Bool {
    Bool::new(state(this).is_some_and(|st| st.fullscreen.get()))
}

/// In full screen a swipe from an edge goes to the app first; a second
/// swipe opens the system's control (games, drawing apps).
extern "C" fn deferred_edges(this: Id, _cmd: Sel) -> NSUInteger {
    if state(this).is_some_and(|st| st.fullscreen.get()) { EDGE_ALL } else { 0 }
}

/// The keyboard's frame on the screen, in the view's points: the part of
/// the view it covers, `None` when it covers nothing.
extern "C" fn keyboard_changes(this: Id, _cmd: Sel, note: Id) {
    let Some(st) = state(this) else { return };
    let _pool = Pool::new();
    // SAFETY: main thread; live notification, view and screen.
    let rect = unsafe {
        let info = msg![Id; note, "userInfo"];
        let value = msg![Id; info, "objectForKey:", UIKeyboardFrameEndUserInfoKey];
        if value.is_null() {
            return;
        }
        let frame = msg_stret![NSRect; value, "CGRectValue"];
        let screen = msg![Id; msg![Id; st.shared.scene.get(), "screen"], "coordinateSpace"];
        let r = msg_stret![NSRect; st.view, "convertRect:fromCoordinateSpace:", frame, screen];
        let bounds = msg_stret![NSRect; st.view, "bounds"];
        // the part inside the view
        let (x0, y0) = (r.origin.x.max(0.0), r.origin.y.max(0.0));
        let (x1, y1) = ((r.origin.x + r.size.width).min(bounds.size.width), (r.origin.y + r.size.height).min(bounds.size.height));
        (x1 > x0 && y1 > y0).then_some([x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32])
    };
    st.set_keyboard(rect, slide(note));
}

extern "C" fn keyboard_hides(this: Id, _cmd: Sel, note: Id) {
    if let Some(st) = state(this) {
        st.set_keyboard(None, slide(note));
    }
}

/// How the keyboard slides (`Window::keyboard_slide`): the time and the
/// curve of a keyboard notification.
fn slide(note: Id) -> (f32, [f32; 4]) {
    // SAFETY: main thread; a live notification.
    unsafe {
        let info = msg![Id; note, "userInfo"];
        let duration = msg![Id; info, "objectForKey:", UIKeyboardAnimationDurationUserInfoKey];
        let curve = msg![Id; info, "objectForKey:", UIKeyboardAnimationCurveUserInfoKey];
        let seconds = if duration.is_null() { 0.0 } else { msg![f64; duration, "doubleValue"] as f32 };
        let curve = if curve.is_null() { 7 } else { msg![NSInteger; curve, "integerValue"] };
        // UIViewAnimationCurve: 0 ease in and out, 1 ease in, 2 ease out,
        // 3 linear; 7 is the keyboard's own (a spring)
        let bezier = match curve {
            0 => [0.42, 0.0, 0.58, 1.0],
            1 => [0.42, 0.0, 1.0, 1.0],
            2 => [0.0, 0.0, 0.58, 1.0],
            3 => [0.0, 0.0, 1.0, 1.0],
            _ => crate::KEYBOARD_CURVE_IOS,
        };
        (seconds.max(0.0), bezier)
    }
}

extern "C" fn appearance_changes(_this: Id, _cmd: Sel, _note: Id) {
    shared().read_appearance();
}

/// Keys while no text field has focus. With a text field the view has
/// the keys (it is the first responder then); the controller only passes
/// them on.
extern "C" fn controller_presses(this: Id, cmd: Sel, presses: Id, event: Id) {
    if let Some(st) = state(this)
        && !st.ime_allowed.get()
    {
        handle_presses(&st, cmd, presses);
    }
    // SAFETY: UIViewController implements the press methods.
    unsafe { super_presses(this, class!("UIViewController"), cmd, presses, event) };
}

// ---------------------------------------------------------------------------
// The view
// ---------------------------------------------------------------------------

pub fn view_class() -> Class {
    static CLASS: OnceLock<usize> = OnceLock::new();
    *CLASS.get_or_init(|| {
        build(c"RfView", class!("UIView"), |b| {
            b.add_pointer_ivar(STATE);
            b.add_protocol(c"UIKeyInput");
            b.add_protocol(c"UITextFieldDelegate");
            // SAFETY: each function has the C signature of its selector.
            unsafe {
                b.add_method(sel!("layoutSubviews"), imp!(layout: Plain), &[VOID]);
                b.add_method(sel!("safeAreaInsetsDidChange"), imp!(safe_area_changes: Plain), &[VOID]);
                b.add_method(sel!("traitCollectionDidChange:"), imp!(traits_change: WithId), &[VOID, ID]);
                b.add_method(sel!("rfDisplayFrame:"), imp!(display_frame: WithId), &[VOID, ID]);
                for name in [sel!("touchesBegan:withEvent:"), sel!("touchesMoved:withEvent:"), sel!("touchesEnded:withEvent:"), sel!("touchesCancelled:withEvent:")] {
                    b.add_method(name, imp!(touches: WithTwo), &[VOID, ID, ID]);
                }
                add_press_methods(b, imp!(view_presses: WithTwo));
                // text input: the view is the first responder while a text
                // field has focus, and then the keyboard shows
                b.add_method(sel!("canBecomeFirstResponder"), imp!(answer_yes: Flag), &[BOOL]);
                b.add_method(sel!("hasText"), imp!(answer_yes: Flag), &[BOOL]);
                b.add_method(sel!("insertText:"), imp!(insert_text: WithId), &[VOID, ID]);
                b.add_method(sel!("deleteBackward"), imp!(delete_backward: Plain), &[VOID]);
                // UITextInputTraits, from the focused field's hints
                // (`Window::set_text_input`: HTML inputmode, enterkeyhint,
                // autocapitalize, autocorrect, autocomplete)
                b.add_method(sel!("keyboardType"), imp!(keyboard_type: Number), &[NSINTEGER]);
                b.add_method(sel!("returnKeyType"), imp!(return_key_type: Number), &[NSINTEGER]);
                b.add_method(sel!("autocapitalizationType"), imp!(capitalization: Number), &[NSINTEGER]);
                b.add_method(sel!("autocorrectionType"), imp!(correction: Number), &[NSINTEGER]);
                b.add_method(sel!("spellCheckingType"), imp!(correction: Number), &[NSINTEGER]);
                b.add_method(sel!("isSecureTextEntry"), imp!(secure_entry: Flag), &[BOOL]);
                b.add_method(sel!("textContentType"), imp!(content_type: extern "C" fn(Id, Sel) -> Id), &[ID]);
                // inputmode="none": an empty input view, so no keyboard shows
                b.add_method(sel!("inputView"), imp!(input_view: extern "C" fn(Id, Sel) -> Id), &[ID]);
                // the field's text is the app's: no quotes and dashes changed
                // behind its back (the app sees only typed text)
                b.add_method(sel!("smartQuotesType"), imp!(trait_no: Number), &[NSINTEGER]);
                b.add_method(sel!("smartDashesType"), imp!(trait_no: Number), &[NSINTEGER]);
                b.add_method(sel!("smartInsertDeleteType"), imp!(trait_no: Number), &[NSINTEGER]);
                b.add_method(sel!("isAccessibilityElement"), imp!(answer_no: Flag), &[BOOL]);
                // the hidden text fields of autofill (fields.rs): touches
                // go to the view, and the view hears what changes in them
                b.add_method(sel!("hitTest:withEvent:"), imp!(hit_test: extern "C" fn(Id, Sel, NSPoint, Id) -> Id), &[ID, rf_objc::encoding::NSPOINT, ID]);
                b.add_method(sel!("rfFieldChanged:"), imp!(field_changed: WithId), &[VOID, ID]);
                b.add_method(sel!("textFieldDidChangeSelection:"), imp!(field_changed: WithId), &[VOID, ID]);
                b.add_method(sel!("textFieldShouldReturn:"), imp!(field_return: extern "C" fn(Id, Sel, Id) -> Bool), &[BOOL, ID]);
                b.add_method(sel!("textFieldShouldBeginEditing:"), imp!(field_may_begin: extern "C" fn(Id, Sel, Id) -> Bool), &[BOOL, ID]);
                b.add_method(
                    sel!("textField:shouldChangeCharactersInRange:replacementString:"),
                    imp!(field_may_change: extern "C" fn(Id, Sel, Id, rf_objc::NSRange, Id) -> Bool),
                    &[BOOL, ID, rf_objc::encoding::NSRANGE, ID],
                );
            }
        }) as usize
    }) as Class
}

/// A touch on a hidden text field of autofill is a touch on the view:
/// renderfi draws the field and places the caret.
extern "C" fn hit_test(this: Id, _cmd: Sel, point: NSPoint, event: Id) -> Id {
    // SAFETY: UIView implements `hitTest:withEvent:`.
    let hit = unsafe { msg_super![Id; this, class!("UIView"), "hitTest:withEvent:", point, event] };
    match state(this) {
        Some(st) if fields::owns(&st, hit) => this,
        _ => hit,
    }
}

/// A hidden text field changed (its text, its selection), or any text
/// field said so: read them all (iOS fills fields in without the focus).
/// For the view (the field's delegate and target) and the controller (the
/// notification).
extern "C" fn field_changed(this: Id, _cmd: Sel, _sender: Id) {
    if let Some(st) = state(this) {
        fields::scan(&st);
    }
}

/// Return in a hidden text field: the Enter key, as from the view.
extern "C" fn field_return(this: Id, _cmd: Sel, _field: Id) -> Bool {
    if let Some(st) = state(this) {
        tap_key(&st, Key::Enter);
    }
    NO
}

/// Only the text field of the edited field takes the keyboard: the app
/// moves the focus (Tab is a key of the app), not UIKit.
extern "C" fn field_may_begin(this: Id, _cmd: Sel, field: Id) -> Bool {
    // SAFETY: a live UITextField.
    let slot = unsafe { msg![NSInteger; field, "tag"] } as i32;
    Bool::new(state(this).is_some_and(|st| st.autofill.borrow().focused() == Some(slot)))
}

/// The text field of a read-only field takes no change.
extern "C" fn field_may_change(this: Id, _cmd: Sel, field: Id, _range: rf_objc::NSRange, _text: Id) -> Bool {
    // SAFETY: a live UITextField.
    let slot = unsafe { msg![NSInteger; field, "tag"] } as i32;
    Bool::new(!state(this).is_some_and(|st| st.autofill.borrow().readonly_text(slot).is_some()))
}

extern "C" fn trait_no(_this: Id, _cmd: Sel) -> NSInteger {
    TRAIT_NO
}

/// The hints of the window of `this` (the defaults without a window).
fn hints(this: Id) -> crate::TextInputHints {
    state(this).map(|st| st.hints.borrow().clone()).unwrap_or_default()
}

extern "C" fn keyboard_type(this: Id, _cmd: Sel) -> NSInteger {
    keyboard_type_of(&hints(this))
}

/// `UIKeyboardType` for a field's hints.
pub fn keyboard_type_of(hints: &crate::TextInputHints) -> NSInteger {
    use crate::Keyboard as K;
    match hints.keyboard {
        K::Email => KEYBOARD_EMAIL,
        K::Url => KEYBOARD_URL,
        K::Tel => KEYBOARD_PHONE_PAD,
        K::Numeric => KEYBOARD_NUMBER_PAD,
        K::Decimal => KEYBOARD_DECIMAL_PAD,
        K::Search => KEYBOARD_WEB_SEARCH,
        K::Text | K::None => KEYBOARD_DEFAULT,
    }
}

extern "C" fn return_key_type(this: Id, _cmd: Sel) -> NSInteger {
    return_key_of(&hints(this))
}

/// `UIReturnKeyType` for a field's hints.
pub fn return_key_of(hints: &crate::TextInputHints) -> NSInteger {
    use crate::EnterKey as E;
    match hints.enter {
        E::Done => RETURN_DONE,
        E::Go => RETURN_GO,
        E::Next => RETURN_NEXT,
        E::Search => RETURN_SEARCH,
        E::Send => RETURN_SEND,
        // iOS has no "previous" key
        E::Default | E::Enter | E::Previous => RETURN_DEFAULT,
    }
}

extern "C" fn capitalization(this: Id, _cmd: Sel) -> NSInteger {
    capitalization_of(&hints(this))
}

/// `UITextAutocapitalizationType` for a field's hints.
pub fn capitalization_of(hints: &crate::TextInputHints) -> NSInteger {
    use crate::Capitalize as C;
    match hints.capitalize {
        C::None => CAPITALIZE_NONE,
        C::Sentences => CAPITALIZE_SENTENCES,
        C::Words => CAPITALIZE_WORDS,
        C::Characters => CAPITALIZE_ALL,
    }
}

extern "C" fn correction(this: Id, _cmd: Sel) -> NSInteger {
    if hints(this).autocorrect { TRAIT_YES } else { TRAIT_NO }
}

extern "C" fn secure_entry(this: Id, _cmd: Sel) -> Bool {
    Bool::new(hints(this).secure)
}

/// HTML `autocomplete` as UIKit's content type, for autofill (passwords,
/// one-time codes from messages, names, addresses, cards, birthdays). The
/// table is `rf_util::autofill::FIELDS`; the constant is looked up by its
/// symbol, so a constant of a newer iOS (the card and birthday ones came
/// in iOS 17) is nil on an older one instead of a failed launch. Nil:
/// nothing to fill in.
extern "C" fn content_type(this: Id, _cmd: Sel) -> Id {
    match rf_util::autofill::ios_content_type(&hints(this)) {
        Some(symbol) => content_type_constant(symbol),
        None => NIL,
    }
}

/// The `NSString` in UIKit's constant named `symbol` (`UITextContentTypeName`),
/// or nil when this iOS has none.
pub fn content_type_constant(symbol: &str) -> Id {
    unsafe extern "C" {
        fn dlsym(handle: *mut std::ffi::c_void, symbol: *const std::ffi::c_char) -> *mut std::ffi::c_void;
    }
    /// `RTLD_DEFAULT` on Apple's systems: every loaded image.
    const RTLD_DEFAULT: *mut std::ffi::c_void = -2isize as *mut std::ffi::c_void;
    let Ok(name) = std::ffi::CString::new(symbol) else { return NIL };
    // SAFETY: dlsym with a valid C string; the symbol is a global
    // `NSString *const` of UIKit, which lives as long as the process.
    unsafe {
        let p = dlsym(RTLD_DEFAULT, name.as_ptr()) as *const Id;
        if p.is_null() { NIL } else { *p }
    }
}

/// `inputmode="none"`: an empty view in place of the keyboard (kept for
/// the life of the process). Else nil: the system's keyboard.
extern "C" fn input_view(this: Id, _cmd: Sel) -> Id {
    if hints(this).keyboard != crate::Keyboard::None {
        return NIL;
    }
    static EMPTY: OnceLock<usize> = OnceLock::new();
    // SAFETY: main thread; a plain UIView, retained for good.
    *EMPTY.get_or_init(|| unsafe { msg![Id; msg![Id; class!("UIView"), "alloc"], "initWithFrame:", NSRect::default()] } as usize) as Id
}

extern "C" fn layout(this: Id, _cmd: Sel) {
    // SAFETY: UIView implements `layoutSubviews`.
    unsafe { msg_super![(); this, class!("UIView"), "layoutSubviews"] };
    if let Some(st) = state(this) {
        st.refresh_size(false);
    }
}

extern "C" fn safe_area_changes(this: Id, _cmd: Sel) {
    // SAFETY: UIView implements `safeAreaInsetsDidChange`.
    unsafe { msg_super![(); this, class!("UIView"), "safeAreaInsetsDidChange"] };
    if let Some(st) = state(this) {
        st.refresh_size(false);
    }
}

/// Dark or light, the accent colour, the screen's scale.
extern "C" fn traits_change(this: Id, _cmd: Sel, previous: Id) {
    // SAFETY: UIView implements `traitCollectionDidChange:`.
    unsafe { msg_super![(); this, class!("UIView"), "traitCollectionDidChange:", previous] };
    if let Some(st) = state(this) {
        st.shared.read_appearance();
        st.refresh_size(false);
    }
}

extern "C" fn display_frame(this: Id, _cmd: Sel, link: Id) {
    if let Some(st) = state(this) {
        st.display_frame(link);
    }
}

/// The modifier keys of an event or a key (`UIKeyModifierFlags`).
fn mods_of(flags: NSInteger) -> Modifiers {
    Modifiers { shift: flags & MOD_SHIFT != 0, ctrl: flags & MOD_CONTROL != 0, alt: flags & MOD_OPTION != 0, logo: flags & MOD_COMMAND != 0 }
}

/// Fingers and pens become `Event::Pointer` (each finger keeps its id from
/// down to up); a mouse or a touchpad on an iPad becomes mouse events.
extern "C" fn touches(this: Id, cmd: Sel, set: Id, event: Id) {
    let Some(st) = state(this) else { return };
    let sh = &st.shared;
    let phase = if cmd == sel!("touchesBegan:withEvent:") {
        0
    } else if cmd == sel!("touchesMoved:withEvent:") {
        1
    } else if cmd == sel!("touchesEnded:withEvent:") {
        2
    } else {
        3
    };
    // SAFETY: main thread; UIKit gives a live set of live touches and a
    // live event. `modifierFlags` and `buttonMask` are iOS 13.4: checked.
    unsafe {
        let mods = if !event.is_null() && rf_objc::responds_to(event, sel!("modifierFlags")) { mods_of(msg![NSInteger; event, "modifierFlags"]) } else { Modifiers::default() };
        let buttons = if !event.is_null() && rf_objc::responds_to(event, sel!("buttonMask")) { msg![NSInteger; event, "buttonMask"] } else { 0 };
        for t in array_items(msg![Id; set, "allObjects"]) {
            let kind = msg![NSInteger; t, "type"];
            let p = msg![NSPoint; t, "locationInView:", this];
            let (x, y) = (p.x as f32, p.y as f32);
            let key = t as usize;
            let known = sh.touch_ids.borrow().iter().find(|e| e.0 == key).map(|e| (e.1, e.2));
            let window = st.id;
            trace!("ios: touch {} (type {kind}) at {x:.0},{y:.0}", ["began", "moved", "ended", "cancelled"][phase]);
            match (phase, known) {
                (0, None) => {
                    let id = sh.next_touch.get();
                    sh.next_touch.set(id.wrapping_add(1).max(1));
                    if kind == TOUCH_INDIRECT_POINTER {
                        let button = if buttons & BUTTON_SECONDARY != 0 { MouseButton::Right } else { MouseButton::Left };
                        sh.touch_ids.borrow_mut().push((key, id, Some(button)));
                        sh.push_move(Event::PointerMoved { window, x, y });
                        sh.push(Event::PointerButton { window, x, y, button, pressed: true, mods });
                    } else {
                        sh.touch_ids.borrow_mut().push((key, id, None));
                        let kind = if kind == TOUCH_PENCIL { PointerKind::Pen } else { PointerKind::Touch };
                        let e = sh.touches.borrow_mut().down(window, id, kind, MouseButton::Left, x, y, mods);
                        sh.push(e);
                    }
                }
                (1, Some((id, button))) => match button {
                    Some(_) => sh.push_move(Event::PointerMoved { window, x, y }),
                    None => {
                        let e = sh.touches.borrow_mut().moved(id, x, y, mods);
                        if let Some(e) = e {
                            sh.push_move(e);
                        }
                    }
                },
                (2 | 3, Some((id, button))) => {
                    sh.touch_ids.borrow_mut().retain(|e| e.0 != key);
                    match button {
                        Some(button) => {
                            sh.push_move(Event::PointerMoved { window, x, y });
                            sh.push(Event::PointerButton { window, x, y, button, pressed: false, mods });
                        }
                        None => {
                            let e = sh.touches.borrow_mut().up(id, Some((x, y)), phase == 3, mods);
                            if let Some(e) = e {
                                sh.push(e);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

/// Keys while a text field has focus (the view is the first responder).
/// The text they type comes through `insertText:`.
extern "C" fn view_presses(this: Id, cmd: Sel, presses: Id, event: Id) {
    if let Some(st) = state(this) {
        handle_presses(&st, cmd, presses);
    }
    // SAFETY: UIView implements the press methods. It passes the press on
    // to the text system (the typed text) and up the responder chain
    // (the controller, which then does not handle it again).
    unsafe { super_presses(this, class!("UIView"), cmd, presses, event) };
}

unsafe fn add_press_methods(b: &mut ClassBuilder, f: rf_objc::Imp) {
    for name in [sel!("pressesBegan:withEvent:"), sel!("pressesEnded:withEvent:"), sel!("pressesCancelled:withEvent:")] {
        // SAFETY: `f` takes (self, _cmd, NSSet*, UIPressesEvent*).
        unsafe { b.add_method(name, f, &[VOID, ID, ID]) };
    }
}

unsafe fn super_presses(this: Id, superclass: Class, cmd: Sel, presses: Id, event: Id) {
    // SAFETY: the superclass implements the three press methods.
    unsafe {
        if cmd == sel!("pressesBegan:withEvent:") {
            msg_super![(); this, superclass, "pressesBegan:withEvent:", presses, event];
        } else if cmd == sel!("pressesEnded:withEvent:") {
            msg_super![(); this, superclass, "pressesEnded:withEvent:", presses, event];
        } else {
            msg_super![(); this, superclass, "pressesCancelled:withEvent:", presses, event];
        }
    }
}

/// Hardware keys (`UIPress.key`, iOS 13.4) become `Event::Key`. While a
/// hidden text field of autofill has the keyboard, it does the editing
/// (letters, arrows, delete, copy and paste) and the app gets its new
/// text: only the keys it leaves alone (Tab, Escape, Enter, the function
/// keys) are key events then, else both would edit.
fn handle_presses(st: &WindowState, cmd: Sel, presses: Id) {
    let pressed = cmd == sel!("pressesBegan:withEvent:");
    let field_edits = st.ime_allowed.get() && st.autofill.borrow().focused().is_some();
    // SAFETY: main thread; a live set of live presses.
    unsafe {
        for p in array_items(msg![Id; presses, "allObjects"]) {
            if !rf_objc::responds_to(p, sel!("key")) {
                continue;
            }
            let k = msg![Id; p, "key"];
            if k.is_null() {
                continue;
            }
            let code = msg![NSInteger; k, "keyCode"] as u16;
            let mods = mods_of(msg![NSInteger; k, "modifierFlags"]);
            let typed = string_from(msg![Id; k, "charactersIgnoringModifiers"]).chars().next();
            let key = hid_key(code, typed).or_else(|| typed.and_then(char_key)).unwrap_or(Key::Unknown(code as u32));
            {
                let mut down = st.keys_down.borrow_mut();
                down.retain(|d| *d != key);
                if pressed {
                    down.push(key.clone());
                }
            }
            st.mods.set(mods);
            if field_edits && !crate::autofill::key_is_the_apps(&key) {
                continue;
            }
            trace!("ios: key {key:?} (HID 0x{code:02x}) {}", if pressed { "down" } else { "up" });
            st.shared.push(Event::Key { window: st.id, key, pressed, repeat: false, mods });
        }
    }
}

/// A key that the keyboard on the screen gave: a press and a release.
fn tap_key(st: &WindowState, key: Key) {
    // a hardware key already gave it (its press is down)
    if st.keys_down.borrow().contains(&key) {
        return;
    }
    let mods = Modifiers::default();
    st.shared.push(Event::Key { window: st.id, key: key.clone(), pressed: true, repeat: false, mods });
    st.shared.push(Event::Key { window: st.id, key, pressed: false, repeat: false, mods });
}

/// Text from the keyboard on the screen, a hardware keyboard, dictation
/// or a paste from the keyboard's bar. A new line is the Enter key and a
/// tab the Tab key, as on the desktop.
extern "C" fn insert_text(this: Id, _cmd: Sel, text: Id) {
    let Some(st) = state(this) else { return };
    // SAFETY: a live NSString.
    let text = unsafe { string_from(text) };
    let mut run = String::new();
    let flush = |run: &mut String| {
        if !run.is_empty() {
            st.shared.push(Event::Text { window: st.id, text: std::mem::take(run) });
        }
    };
    for c in text.chars() {
        match c {
            '\n' | '\r' => {
                flush(&mut run);
                tap_key(&st, Key::Enter);
            }
            '\t' => {
                flush(&mut run);
                tap_key(&st, Key::Tab);
            }
            c => run.push(c),
        }
    }
    flush(&mut run);
}

extern "C" fn delete_backward(this: Id, _cmd: Sel) {
    if let Some(st) = state(this) {
        tap_key(&st, Key::Backspace);
    }
}
