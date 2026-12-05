//! Android backend: the NDK's native activity (`libandroid`), with no
//! crates and no Java of its own yet.
//!
//! # Starting: the app's own `main`
//!
//! Android starts an app as a shared library: `NativeActivity` loads
//! `lib<name>.so` and calls `ANativeActivity_onCreate`. A renderfi app is
//! a program with a `main`. `scripts/build_android.sh` links the program
//! as a shared object that exports `main` and `ANativeActivity_onCreate`
//! (this file); `ANativeActivity_onCreate` runs the program's `main` on a
//! thread of its own, the app thread. So every app runs unchanged:
//! `Platform::new` and `wait_events` work as on the desktop.
//!
//! # Two threads
//!
//! The activity's callbacks run on Android's main thread. They note what
//! happened in [`ACTIVITY`] and wake the app thread's looper
//! (`ALooper_wake`). The app thread's `wait_events` blocks in
//! `ALooper_pollOnce`, takes the notes and makes [`Event`]s. A window or an
//! input queue that goes away is handed back before the callback returns
//! (the callback waits for the app thread).
//!
//! # Output
//!
//! An app's stdout and stderr go nowhere on Android: they are sent to the
//! system log (`adb logcat -s renderfi`), a line at a time.

mod ffi;
mod motion;

use std::cell::{Cell, RefCell};
use std::ffi::{CString, c_char, c_int, c_void};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use rf_util::time::Instant;

use super::clipboard::{Answer, Want};
use super::frame_clock::{DEFAULT_FRAME_INTERVAL, DisplayClock};
use super::touch::Touches;
use super::{BackendImpl, WakeImpl, WindowImpl, trace};
use crate::keycode::android_key;
use crate::{
    Appearance, Backend, CursorIcon, DragAction, DragIcon, Error, Event, FrameSource, FrameTime, Lifecycle, MimeData, Modifiers,
    MouseButton, PointerDevices, PointerKind, RawHandle, Selection, WheelSource, WindowDesc, WindowId,
};
use ffi::*;

// ---------------------------------------------------------------------------
// The activity side (Android's main thread)
// ---------------------------------------------------------------------------

/// What the activity's callbacks tell the app thread.
#[derive(Clone, Debug, PartialEq)]
enum Note {
    WindowCreated,
    WindowResized,
    RedrawNeeded,
    WindowDestroyed,
    QueueCreated,
    QueueDestroyed,
    Start,
    Stop,
    Focus(bool),
    ContentRect(ARect),
    Configuration,
    LowMemory,
    Destroy,
    /// The system bars and the cutout (top, right, bottom, left) and the
    /// keyboard's height, in pixels (`RenderfiActivity.nativeInsets`).
    Insets([i32; 5]),
    /// The keyboard starts to slide in or out, in this many milliseconds
    /// (`RenderfiActivity.nativeKeyboardSlide`, from the insets animation).
    KeyboardSlide(i32),
    /// Text the keyboard typed.
    Text(String),
    /// The surface's size in pixels, from `surfaceChanged`: it comes before
    /// `WindowResized` and `RedrawNeeded` (`RenderfiActivity.nativeSurfaceSize`).
    SurfaceSize(i32, i32),
    /// The keyboard's composing text (empty: none).
    Preedit(String),
    /// The keyboard ended its composing text and keeps it
    /// (`finishComposingText`).
    FinishComposing,
    /// A key the keyboard sent (an Android key code: delete, Enter).
    Key(i32),
    /// The autofill service filled a field in: the id of the virtual
    /// child and its text (`RenderfiActivity.nativeAutofill`).
    Autofill(i32, String),
}

/// Shared by the two threads. Raw pointers as `usize`, so it is `Send`.
struct Activity {
    activity: usize,
    /// The app thread's looper, 0 until the backend connects.
    looper: usize,
    /// The window Android gave (acquired), 0 while there is none.
    window: usize,
    /// The input queue, 0 while there is none.
    queue: usize,
    notes: Vec<Note>,
    /// The app thread took the notes up to this count of hand-backs.
    handed_back: u64,
    asked_back: u64,
}

static ACTIVITY: Mutex<Activity> = Mutex::new(Activity { activity: 0, looper: 0, window: 0, queue: 0, notes: Vec::new(), handed_back: 0, asked_back: 0 });
static HANDED: Condvar = Condvar::new();

fn activity() -> std::sync::MutexGuard<'static, Activity> {
    ACTIVITY.lock().unwrap_or_else(|e| e.into_inner())
}

/// Notes `n` and wakes the app thread.
fn note(n: Note) {
    let mut a = activity();
    a.notes.push(n);
    if a.looper != 0 {
        // SAFETY: the app thread's looper (acquired); thread-safe.
        unsafe { ALooper_wake(a.looper as *mut ALooper) };
    }
}

/// Notes `n` and waits until the app thread took it (a window or a queue
/// that goes away must not be used after the callback returns). Gives up
/// after two seconds (an app thread that is stuck).
fn note_and_wait(n: Note) {
    note_and_wait_for(n, Duration::from_secs(2));
}

/// [`note_and_wait`] with a time limit of its own.
fn note_and_wait_for(n: Note, limit: Duration) {
    let mut a = activity();
    if a.looper == 0 {
        // no app thread yet: nothing uses the window or the queue
        a.notes.push(n);
        return;
    }
    a.asked_back += 1;
    let want = a.asked_back;
    a.notes.push(n);
    // SAFETY: as in `note`.
    unsafe { ALooper_wake(a.looper as *mut ALooper) };
    let _ = HANDED.wait_timeout_while(a, limit, |a| a.handed_back < want);
}

/// Ends every wait of [`note_and_wait`] (the app thread is done with what
/// it was asked).
fn hand_back() {
    let mut a = activity();
    a.handed_back = a.asked_back;
    HANDED.notify_all();
}

/// The entry point Android calls (on its main thread) when the activity
/// starts. Exported by the program (`scripts/build_android.sh`).
///
/// # Safety
/// Called by Android with a live activity.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ANativeActivity_onCreate(act: *mut ANativeActivity, _saved: *mut c_void, _saved_size: usize) {
    log_to_logcat();
    env_from_property();
    // SAFETY: Android gives a live activity.
    unsafe { app_folders(act) };
    // the Java side (RenderfiActivity): calls into it, and its answers
    // SAFETY: the activity's VM, the env of this thread and its object.
    unsafe {
        rf_jni::set_activity((*act).vm, (*act).env, (*act).clazz);
        register_natives((*act).env, (*act).clazz);
    }
    // SAFETY: Android gives a live activity with its callback table.
    unsafe {
        let cb = &mut *(*act).callbacks;
        cb.onStart = Some(on_start);
        cb.onResume = Some(on_resume);
        cb.onPause = Some(on_pause);
        cb.onStop = Some(on_stop);
        cb.onDestroy = Some(on_destroy);
        cb.onWindowFocusChanged = Some(on_focus);
        cb.onNativeWindowCreated = Some(on_window_created);
        cb.onNativeWindowResized = Some(on_window_resized);
        cb.onNativeWindowRedrawNeeded = Some(on_redraw_needed);
        cb.onNativeWindowDestroyed = Some(on_window_destroyed);
        cb.onInputQueueCreated = Some(on_queue_created);
        cb.onInputQueueDestroyed = Some(on_queue_destroyed);
        cb.onContentRectChanged = Some(on_content_rect);
        cb.onConfigurationChanged = Some(on_configuration);
        cb.onLowMemory = Some(on_low_memory);
    }
    let first = {
        let mut a = activity();
        let first = a.activity == 0;
        a.activity = act as usize;
        first
    };
    if first {
        std::thread::Builder::new().name("renderfi-app".into()).spawn(run_main).expect("the app thread starts");
    }
}

/// The app thread: the program's own `main` (exported by the program, see
/// the module docs). When it returns the activity ends.
fn run_main() {
    type Main = unsafe extern "C" fn(c_int, *const *const c_char) -> c_int;
    unsafe extern "C" {
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }
    // RTLD_DEFAULT on Android (bionic): a null handle
    // SAFETY: a plain symbol lookup.
    let main = unsafe { dlsym(std::ptr::null_mut(), c"main".as_ptr()) };
    if main.is_null() {
        eprintln!("rf-platform: the program exports no `main`: build it with scripts/build_android.sh");
        return;
    }
    let name = c"renderfi";
    let argv = [name.as_ptr(), std::ptr::null()];
    // SAFETY: `main` is the program's C entry point.
    let code = unsafe { std::mem::transmute::<*mut c_void, Main>(main)(1, argv.as_ptr()) };
    eprintln!("rf-platform: the app's main returned {code}; the activity ends");
    let act = activity().activity;
    if act != 0 {
        // SAFETY: the live activity; this may be called from any thread.
        unsafe { ANativeActivity_finish(act as *mut ANativeActivity) };
    }
}

/// The native methods of `RenderfiActivity` that rf-platform answers (an
/// app built without the class has none: then nothing is registered).
unsafe fn register_natives(env: *mut c_void, activity: *mut c_void) {
    use rf_jni::Native;
    unsafe extern "C" fn insets(_env: *mut c_void, _class: *mut c_void, top: i32, right: i32, bottom: i32, left: i32, keyboard: i32) {
        note(Note::Insets([top, right, bottom, left, keyboard]));
    }
    unsafe extern "C" fn keyboard_slide(_env: *mut c_void, _class: *mut c_void, millis: i32) {
        note(Note::KeyboardSlide(millis));
    }
    unsafe extern "C" fn text(env: *mut c_void, _class: *mut c_void, s: *mut c_void) {
        // SAFETY: Java gives its env and a String.
        note(Note::Text(unsafe { java_text(env, s) }));
    }
    unsafe extern "C" fn preedit(env: *mut c_void, _class: *mut c_void, s: *mut c_void) {
        // SAFETY: as above.
        note(Note::Preedit(unsafe { java_text(env, s) }));
    }
    unsafe extern "C" fn finish_composing(_env: *mut c_void, _class: *mut c_void) {
        note(Note::FinishComposing);
    }
    unsafe extern "C" fn key(_env: *mut c_void, _class: *mut c_void, code: i32) {
        note(Note::Key(code));
    }
    unsafe extern "C" fn surface_size(_env: *mut c_void, _class: *mut c_void, width: i32, height: i32) {
        note(Note::SurfaceSize(width, height));
    }
    unsafe extern "C" fn autofill(env: *mut c_void, _class: *mut c_void, id: i32, s: *mut c_void) {
        // SAFETY: Java gives its env and a String.
        note(Note::Autofill(id, unsafe { java_text(env, s) }));
    }
    let natives = [
        Native { name: c"nativeInsets", signature: c"(IIIII)V", function: insets as *mut c_void },
        Native { name: c"nativeKeyboardSlide", signature: c"(I)V", function: keyboard_slide as *mut c_void },
        Native { name: c"nativeText", signature: c"(Ljava/lang/String;)V", function: text as *mut c_void },
        Native { name: c"nativePreedit", signature: c"(Ljava/lang/String;)V", function: preedit as *mut c_void },
        Native { name: c"nativeFinishComposing", signature: c"()V", function: finish_composing as *mut c_void },
        Native { name: c"nativeKey", signature: c"(I)V", function: key as *mut c_void },
        Native { name: c"nativeSurfaceSize", signature: c"(II)V", function: surface_size as *mut c_void },
        Native { name: c"nativeAutofill", signature: c"(ILjava/lang/String;)V", function: autofill as *mut c_void },
    ];
    // SAFETY: the env of this thread and the live activity's class.
    unsafe {
        let Some(e) = rf_jni::env() else { return };
        let _ = env;
        let class = e.object_class(activity);
        if e.register_natives(class, &natives).is_err() {
            eprintln!("rf-platform: the activity is not RenderfiActivity: no keyboard, insets or haptics");
        }
    }
}

/// The text of a Java string given to a native method.
unsafe fn java_text(_env: *mut c_void, s: *mut c_void) -> String {
    // (the native method runs on Android's main thread: its env)
    rf_jni::env().map(|e| unsafe { e.text(s) }).unwrap_or_default()
}

unsafe extern "C" fn on_start(_a: *mut ANativeActivity) {
    note(Note::Start);
}
unsafe extern "C" fn on_resume(_a: *mut ANativeActivity) {}
unsafe extern "C" fn on_pause(_a: *mut ANativeActivity) {}
unsafe extern "C" fn on_stop(_a: *mut ANativeActivity) {
    note(Note::Stop);
}
unsafe extern "C" fn on_destroy(_a: *mut ANativeActivity) {
    note(Note::Destroy);
}
unsafe extern "C" fn on_focus(_a: *mut ANativeActivity, focused: c_int) {
    note(Note::Focus(focused != 0));
}
unsafe extern "C" fn on_window_created(_a: *mut ANativeActivity, window: *mut ANativeWindow) {
    // SAFETY: a live window; we keep one reference until it is replaced.
    unsafe { ANativeWindow_acquire(window) };
    let old = std::mem::replace(&mut activity().window, window as usize);
    if old != 0 {
        // SAFETY: the reference taken for the old window.
        unsafe { ANativeWindow_release(old as *mut ANativeWindow) };
    }
    note(Note::WindowCreated);
}
unsafe extern "C" fn on_window_resized(_a: *mut ANativeActivity, _w: *mut ANativeWindow) {
    note(Note::WindowResized);
}
/// Android wants the window drawn before this returns: until then it
/// shows the last frame stretched to the new shape (a turn of the device).
/// So it waits for the app's next frame (`AndroidWindow::presented`), at
/// most half a second (Android gives up on an app after five).
unsafe extern "C" fn on_redraw_needed(_a: *mut ANativeActivity, _w: *mut ANativeWindow) {
    note_and_wait_for(Note::RedrawNeeded, Duration::from_millis(500));
}
unsafe extern "C" fn on_window_destroyed(_a: *mut ANativeActivity, _w: *mut ANativeWindow) {
    note_and_wait(Note::WindowDestroyed);
}
unsafe extern "C" fn on_queue_created(_a: *mut ANativeActivity, queue: *mut AInputQueue) {
    activity().queue = queue as usize;
    note(Note::QueueCreated);
}
unsafe extern "C" fn on_queue_destroyed(_a: *mut ANativeActivity, _q: *mut AInputQueue) {
    note_and_wait(Note::QueueDestroyed);
}
unsafe extern "C" fn on_content_rect(_a: *mut ANativeActivity, rect: *const ARect) {
    // SAFETY: Android gives a live rectangle.
    note(Note::ContentRect(unsafe { *rect }));
}
unsafe extern "C" fn on_configuration(_a: *mut ANativeActivity) {
    note(Note::Configuration);
}
unsafe extern "C" fn on_low_memory(_a: *mut ANativeActivity) {
    note(Note::LowMemory);
}

/// An Android app has no environment of its own: the variables come from
/// the system properties `debug.renderfi.env` and `debug.renderfi.env2`
/// (for what does not fit into the first: 91 bytes each), `NAME=value;NAME=value`
/// (`adb shell setprop debug.renderfi.env "RF_PLATFORM_LOG=1"`;
/// `scripts/build_android.sh` sets it from the shell's `RF_` variables).
/// Read once, before the app's code runs.
fn env_from_property() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        unsafe extern "C" {
            fn __system_property_get(name: *const c_char, value: *mut c_char) -> c_int;
        }
        // (a property holds at most 91 bytes: what does not fit goes into
        // the second one, as scripts/build_android.sh does it)
        for name in [c"debug.renderfi.env", c"debug.renderfi.env2"] {
            let mut value = [0 as c_char; 92]; // PROP_VALUE_MAX
            // SAFETY: a NUL-terminated name and a buffer of PROP_VALUE_MAX bytes.
            let n = unsafe { __system_property_get(name.as_ptr(), value.as_mut_ptr()) };
            if n <= 0 {
                continue;
            }
            // SAFETY: the property call wrote a NUL-terminated string.
            let text = unsafe { std::ffi::CStr::from_ptr(value.as_ptr()) }.to_string_lossy().into_owned();
            for pair in text.split(';') {
                if let Some((k, v)) = pair.split_once('=')
                    && !k.trim().is_empty()
                {
                    // SAFETY: before the app thread starts, on Android's main
                    // thread: nothing else reads the environment yet.
                    unsafe { std::env::set_var(k.trim(), v.trim()) };
                }
            }
        }
    });
}

/// An Android app has no home: `HOME` is the app's private files folder
/// and `XDG_CACHE_HOME` its cache folder (next to it), so code that keeps
/// files there (the font cache of rf-text, saved state) has a place. Set
/// before the app thread starts.
unsafe fn app_folders(act: *mut ANativeActivity) {
    // SAFETY: a live activity; its path is a NUL-terminated string or null.
    let files = unsafe {
        let p = (*act).internalDataPath;
        if p.is_null() {
            return;
        }
        std::path::PathBuf::from(std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned())
    };
    let home_is_set = std::env::var_os("HOME").is_some_and(|h| h != "/" && !h.is_empty());
    // SAFETY: on Android's main thread before the app thread starts:
    // nothing else reads the environment yet.
    unsafe {
        if !home_is_set {
            std::env::set_var("HOME", &files);
        }
        if std::env::var_os("XDG_CACHE_HOME").is_none()
            && let Some(data) = files.parent()
        {
            std::env::set_var("XDG_CACHE_HOME", data.join("cache"));
        }
    }
}

/// Sends stdout and stderr to the system log, a line at a time (an app's
/// output goes nowhere on Android otherwise).
fn log_to_logcat() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        unsafe extern "C" {
            fn pipe(fds: *mut c_int) -> c_int;
            fn dup2(old: c_int, new: c_int) -> c_int;
            fn read(fd: c_int, buf: *mut c_void, n: usize) -> isize;
        }
        let mut fds = [0 as c_int; 2];
        // SAFETY: plain POSIX calls on our own descriptors.
        unsafe {
            if pipe(fds.as_mut_ptr()) != 0 {
                return;
            }
            dup2(fds[1], 1);
            dup2(fds[1], 2);
        }
        let fd = fds[0];
        let _ = std::thread::Builder::new().name("renderfi-log".into()).spawn(move || {
            let mut line = Vec::new();
            let mut buf = [0u8; 512];
            loop {
                // SAFETY: our pipe's read end and our buffer.
                let n = unsafe { read(fd, buf.as_mut_ptr().cast(), buf.len()) };
                if n <= 0 {
                    break;
                }
                for &b in &buf[..n as usize] {
                    if b == b'\n' {
                        let text = CString::new(std::mem::take(&mut line)).unwrap_or_default();
                        // SAFETY: NUL-terminated strings.
                        unsafe { __android_log_write(LOG_INFO, c"renderfi".as_ptr(), text.as_ptr()) };
                    } else {
                        line.push(b);
                    }
                }
            }
        });
    });
}

// ---------------------------------------------------------------------------
// The app thread
// ---------------------------------------------------------------------------

/// Wakes `wait_events` from any thread.
struct Wake {
    looper: usize,
    woken: AtomicBool,
}

impl WakeImpl for Wake {
    fn wake(&self) {
        self.woken.store(true, Ordering::SeqCst);
        // SAFETY: the app thread's looper (acquired); thread-safe.
        unsafe { ALooper_wake(self.looper as *mut ALooper) };
    }
}

/// The app thread's state, shared by the backend, its window and the
/// choreographer's callback.
struct Shared {
    looper: *mut ALooper,
    /// The game rotation vector sensor (motion.rs).
    sensor: motion::Sensor,
    wake: Arc<Wake>,
    events: RefCell<Vec<Event>>,
    windows: RefCell<Vec<Rc<WindowState>>>,
    /// The input queue attached to our looper (0: none).
    queue: Cell<usize>,
    /// The native window we use now (0: none).
    window: Cell<usize>,
    /// How many native windows Android gave (`RawHandle::AndroidNdk`).
    serial: Cell<u32>,
    /// The last content rect (for a window made after it came).
    content: Cell<Option<ARect>>,
    /// The surface's last size from `surfaceChanged`, in pixels.
    surface_size: Cell<Option<(u32, u32)>>,
    /// `on_redraw_needed` waits for the next frame (`RedrawNeeded`).
    redraw_wait: Cell<bool>,
    /// Since when (the platform log says how long the redraw took).
    redraw_since: Cell<Option<Instant>>,
    /// Display pixels per logical pixel (density / 160).
    scale: Cell<f32>,
    appearance: Cell<Appearance>,
    /// The activity is started (visible): frames are drawn.
    started: Cell<bool>,
    /// The app was stopped and got `Lifecycle::Freeze`: the next start
    /// sends `Resume`.
    frozen: Cell<bool>,
    touches: RefCell<Touches>,
    mods: Cell<Modifiers>,
    /// The last insets from the Java side (they can come before the window).
    insets: Cell<Option<[i32; 5]>>,
    /// Seconds of the keyboard's last slide (its insets animation).
    keyboard_slide: Cell<f32>,
}

thread_local! {
    static SHARED: RefCell<Option<Rc<Shared>>> = const { RefCell::new(None) };
}

fn shared() -> Option<Rc<Shared>> {
    SHARED.with(|s| s.borrow().clone())
}

impl Shared {
    fn push(&self, e: Event) {
        self.events.borrow_mut().push(e);
    }

    /// Reads the screen density and night mode from the configuration.
    fn read_configuration(&self) {
        let act = activity().activity;
        if act == 0 {
            return;
        }
        // SAFETY: the live activity's asset manager; the configuration is ours.
        unsafe {
            let config = AConfiguration_new();
            AConfiguration_fromAssetManager(config, (*(act as *mut ANativeActivity)).assetManager);
            let density = AConfiguration_getDensity(config);
            let dark = AConfiguration_getUiModeNight(config) == UI_MODE_NIGHT_YES;
            AConfiguration_delete(config);
            let scale = if density > 0 && density < 0xfffe { density as f32 / DENSITY_DEFAULT as f32 } else { 1.0 };
            self.scale.set(scale);
            let old = self.appearance.get();
            let (accent, reduced_motion, high_contrast) = settings();
            let new = Appearance { dark, accent, reduced_motion, high_contrast, ..old };
            if new != old {
                self.appearance.set(new);
                for w in self.windows.borrow().iter() {
                    w.redraw.set(true);
                }
            }
        }
    }

    /// Takes the activity's notes and makes events of them.
    fn take_notes(&self) {
        let (notes, window, queue) = {
            let mut a = activity();
            (std::mem::take(&mut a.notes), a.window, a.queue)
        };
        let mut give_back = false;
        for n in notes {
            trace!("android: {n:?}");
            match n {
                Note::WindowCreated => {
                    self.window.set(window);
                    self.serial.set(self.serial.get().wrapping_add(1));
                    for w in self.windows.borrow().iter() {
                        w.native.set(window);
                        w.serial.set(self.serial.get());
                        w.refresh_size(true);
                    }
                }
                Note::WindowResized | Note::RedrawNeeded | Note::Configuration => {
                    if n == Note::Configuration {
                        // the languages or the regional format may be new
                        crate::locale::changed();
                        // the display may have turned (the device's tilt)
                        self.sensor.configuration_changed();
                    }
                    self.read_configuration();
                    for w in self.windows.borrow().iter() {
                        w.refresh_size(n == Note::RedrawNeeded);
                    }
                    if n == Note::RedrawNeeded {
                        // the wait of on_redraw_needed ends with the next
                        // frame (AndroidWindow::presented); with no window
                        // that can draw, at once
                        let draws = self.started.get() && self.windows.borrow().iter().any(|w| w.native.get() != 0);
                        if draws {
                            self.redraw_wait.set(true);
                            self.redraw_since.set(Some(Instant::now()));
                        } else {
                            give_back = true;
                        }
                    }
                }
                Note::WindowDestroyed => {
                    self.window.set(0);
                    for w in self.windows.borrow().iter() {
                        w.native.set(0);
                    }
                    give_back = true;
                }
                Note::QueueCreated => self.attach_queue(queue),
                Note::QueueDestroyed => {
                    self.attach_queue(0);
                    activity().queue = 0;
                    give_back = true;
                }
                Note::Start => {
                    self.started.set(true);
                    if self.frozen.replace(false) {
                        self.push(Event::Lifecycle { window: WindowId::APP, change: Lifecycle::Resume });
                    }
                    for w in self.windows.borrow().iter() {
                        self.push(Event::Lifecycle { window: w.id, change: Lifecycle::Shown });
                        w.redraw.set(true);
                    }
                }
                Note::Stop => {
                    self.started.set(false);
                    self.frozen.set(true);
                    self.push(Event::Lifecycle { window: WindowId::APP, change: Lifecycle::Freeze });
                    for w in self.windows.borrow().iter() {
                        self.push(Event::Lifecycle { window: w.id, change: Lifecycle::Hidden });
                    }
                }
                Note::Focus(focused) => {
                    for w in self.windows.borrow().iter() {
                        self.push(Event::Focused { window: w.id, focused });
                    }
                }
                Note::SurfaceSize(w, h) => {
                    if w > 0 && h > 0 {
                        self.surface_size.set(Some((w as u32, h as u32)));
                    }
                }
                Note::ContentRect(r) => {
                    self.content.set(Some(r));
                    for w in self.windows.borrow().iter() {
                        w.content.set(Some(r));
                        w.refresh_size(true);
                    }
                }
                Note::LowMemory => self.push(Event::Lifecycle { window: WindowId::APP, change: Lifecycle::LowMemory }),
                Note::KeyboardSlide(millis) => self.keyboard_slide.set(millis.max(0) as f32 / 1000.0),
                Note::Insets(i) => {
                    self.insets.set(Some(i));
                    for w in self.windows.borrow().iter() {
                        w.insets.set(Some(i));
                        w.refresh_size(true);
                    }
                }
                Note::Text(text) => {
                    if let Some(w) = self.windows.borrow().first()
                        && w.ime_allowed.get()
                    {
                        // the commit takes the place of the composing text:
                        // with nothing before a line break, nothing does
                        if text.split('\n').next() == Some("") {
                            self.push(Event::ImePreedit { window: w.id, text: String::new(), cursor: None });
                        }
                        // a new line from the keyboard is the Enter key
                        for (i, part) in text.split('\n').enumerate() {
                            if i > 0 {
                                self.tap(w.id, crate::Key::Enter);
                            }
                            if !part.is_empty() {
                                self.push(Event::Text { window: w.id, text: part.to_string() });
                            }
                        }
                    }
                }
                Note::Preedit(text) => {
                    if let Some(w) = self.windows.borrow().first()
                        && w.ime_allowed.get()
                    {
                        let cursor = (!text.is_empty()).then_some((text.len(), text.len()));
                        self.push(Event::ImePreedit { window: w.id, text, cursor });
                    }
                }
                Note::FinishComposing => {
                    if let Some(w) = self.windows.borrow().first()
                        && w.ime_allowed.get()
                    {
                        self.push(Event::ImeFinish { window: w.id });
                    }
                }
                Note::Key(code) => {
                    if let (Some(w), (Some(key), _)) = (self.windows.borrow().first(), android_key(code, false)) {
                        self.tap(w.id, key);
                    }
                }
                Note::Autofill(slot, text) => {
                    if let Some(w) = self.windows.borrow().first() {
                        let field = w.autofill.borrow_mut().reported(slot, &text, None);
                        if let Some(field) = field {
                            trace!("android: autofill filled field {slot} in");
                            self.push(Event::Autofill { window: w.id, field, text, selection: None });
                        }
                    }
                }
                // The activity goes; the app does not. Android makes a new
                // activity in the same process (a relaunch, or the user
                // opens the app again): it gets this app thread and its
                // window gets a new surface. So nothing ends here.
                Note::Destroy => {
                    self.started.set(false);
                }
            }
        }
        if give_back {
            hand_back();
        }
    }

    /// Takes the input of `queue` from our looper (0: none).
    fn attach_queue(&self, queue: usize) {
        let old = self.queue.replace(queue);
        // SAFETY: live queues (the old one until its callback returns); our looper.
        unsafe {
            if old != 0 {
                AInputQueue_detachLooper(old as *mut AInputQueue);
            }
            if queue != 0 {
                AInputQueue_attachLooper(queue as *mut AInputQueue, self.looper, IDENT_INPUT, None, std::ptr::null_mut());
            }
        }
    }

    /// Every input event that waits: touches, the mouse, keys.
    fn read_input(&self) {
        let queue = self.queue.get() as *mut AInputQueue;
        if queue.is_null() {
            return;
        }
        let Some(window) = self.windows.borrow().first().cloned() else { return };
        loop {
            let mut event: *mut AInputEvent = std::ptr::null_mut();
            // SAFETY: our attached queue; the event is ours until finished.
            unsafe {
                if AInputQueue_getEvent(queue, &mut event) < 0 {
                    break;
                }
                if AInputQueue_preDispatchEvent(queue, event) != 0 {
                    // the system's input method took it
                    continue;
                }
                let handled = match AInputEvent_getType(event) {
                    INPUT_EVENT_TYPE_MOTION => self.motion(&window, event),
                    INPUT_EVENT_TYPE_KEY => self.key(&window, event),
                    _ => false,
                };
                AInputQueue_finishEvent(queue, event, handled as c_int);
            }
        }
    }

    /// Fingers and pens as `Event::Pointer`, a mouse as mouse events.
    unsafe fn motion(&self, w: &WindowState, e: *mut AInputEvent) -> bool {
        let scale = self.scale.get();
        // SAFETY: a live motion event.
        unsafe {
            let action = AMotionEvent_getAction(e);
            let kind = action & ACTION_MASK;
            let index = ((action >> ACTION_POINTER_INDEX_SHIFT) & 0xff) as usize;
            let mods = meta_mods(AMotionEvent_getMetaState(e));
            let at = |i: usize| (AMotionEvent_getX(e, i) / scale, AMotionEvent_getY(e, i) / scale);
            let tool = AMotionEvent_getToolType(e, index);
            let window = w.id;
            if tool == TOOL_TYPE_MOUSE {
                let (x, y) = at(0);
                let buttons = AMotionEvent_getButtonState(e);
                let button = if buttons & BUTTON_SECONDARY != 0 {
                    MouseButton::Right
                } else if buttons & BUTTON_TERTIARY != 0 {
                    MouseButton::Middle
                } else {
                    MouseButton::Left
                };
                match kind {
                    ACTION_DOWN => {
                        self.push(Event::PointerMoved { window, x, y });
                        self.push(Event::PointerButton { window, x, y, button, pressed: true, mods });
                    }
                    ACTION_UP | ACTION_CANCEL => self.push(Event::PointerButton { window, x, y, button, pressed: false, mods }),
                    ACTION_MOVE | ACTION_HOVER_MOVE => self.push(Event::PointerMoved { window, x, y }),
                    ACTION_SCROLL => {
                        let notch = super::WHEEL_NOTCH_PX;
                        let dx = -AMotionEvent_getAxisValue(e, AXIS_HSCROLL, 0) * notch;
                        let dy = -AMotionEvent_getAxisValue(e, AXIS_VSCROLL, 0) * notch;
                        self.push(Event::Wheel { window, dx, dy, mods, source: WheelSource::Wheel });
                    }
                    _ => return false,
                }
                return true;
            }
            let pointer_kind = |i: usize| match AMotionEvent_getToolType(e, i) {
                TOOL_TYPE_STYLUS | TOOL_TYPE_ERASER => PointerKind::Pen,
                _ => PointerKind::Touch,
            };
            // ids from 1: Android's start at 0
            let id = |i: usize| AMotionEvent_getPointerId(e, i).max(0) as u32 + 1;
            let mut touches = self.touches.borrow_mut();
            match kind {
                ACTION_DOWN | ACTION_POINTER_DOWN => {
                    let (x, y) = at(index);
                    trace!("android: touch down at {x}, {y}");
                    let ev = touches.down(window, id(index), pointer_kind(index), MouseButton::Left, x, y, mods);
                    self.push(ev);
                }
                ACTION_MOVE => {
                    for i in 0..AMotionEvent_getPointerCount(e) {
                        let (x, y) = at(i);
                        if let Some(ev) = touches.moved(id(i), x, y, mods) {
                            super::touch::push_move(&mut self.events.borrow_mut(), ev);
                        }
                    }
                }
                ACTION_UP | ACTION_POINTER_UP => {
                    if let Some(ev) = touches.up(id(index), Some(at(index)), false, mods) {
                        self.push(ev);
                    }
                }
                ACTION_CANCEL => {
                    let mut out = Vec::new();
                    touches.cancel_all(None, mods, &mut out);
                    self.events.borrow_mut().extend(out);
                }
                _ => return false,
            }
            true
        }
    }

    /// Hardware keys (and the keys of the keyboard on the screen that come
    /// as key events): `Event::Key`, and the US layout's character as
    /// `Event::Text` while a field takes text. Back is Escape; the system
    /// still goes back when the app does not take it.
    unsafe fn key(&self, w: &WindowState, e: *mut AInputEvent) -> bool {
        // SAFETY: a live key event.
        unsafe {
            let action = AKeyEvent_getAction(e);
            if action != KEY_ACTION_DOWN && action != KEY_ACTION_UP {
                return false;
            }
            let code = AKeyEvent_getKeyCode(e);
            let mods = meta_mods(AKeyEvent_getMetaState(e));
            self.mods.set(mods);
            let (key, ch) = android_key(code, mods.shift);
            let Some(key) = key else { return false };
            let pressed = action == KEY_ACTION_DOWN;
            let repeat = pressed && AKeyEvent_getRepeatCount(e) > 0;
            self.push(Event::Key { window: w.id, key, pressed, repeat, mods });
            if pressed
                && w.ime_allowed.get()
                && !mods.ctrl
                && !mods.logo
                && let Some(c) = ch
            {
                self.push(Event::Text { window: w.id, text: c.to_string() });
            }
            // Back: the app saw it; the system still takes it (it goes back)
            code != 4
        }
    }
}

impl Shared {
    /// A key the keyboard on the screen sent: a press and a release.
    fn tap(&self, window: WindowId, key: crate::Key) {
        let mods = Modifiers::default();
        self.push(Event::Key { window, key: key.clone(), pressed: true, repeat: false, mods });
        self.push(Event::Key { window, key, pressed: false, repeat: false, mods });
    }
}

/// The appearance beyond dark mode (`RenderfiActivity.appearance`): the
/// accent colour (Android 12 and later), reduced motion (the animations
/// are off) and more contrast (Android 14 and later).
fn settings() -> (Option<u32>, bool, bool) {
    let r = rf_jni::call("appearance", "()[I", rf_jni::Ret::Object, &[], |env, v| match v {
        // SAFETY: the method returns an int[4].
        rf_jni::Value::Object(a) if !a.is_null() => unsafe { env.ints(a) },
        _ => Vec::new(),
    });
    match r.as_deref() {
        Ok([has_accent, accent, reduced, contrast]) => ((*has_accent != 0).then_some(*accent as u32), *reduced != 0, *contrast != 0),
        _ => (None, false, false),
    }
}

fn meta_mods(meta: i32) -> Modifiers {
    Modifiers { shift: meta & META_SHIFT_ON != 0, ctrl: meta & META_CTRL_ON != 0, alt: meta & META_ALT_ON != 0, logo: meta & META_META_ON != 0 }
}

/// The one window: the activity's.
struct WindowState {
    id: WindowId,
    /// The `ANativeWindow*` (0 while the app is in the background).
    native: Cell<usize>,
    /// The serial of that window (`Shared::serial`).
    serial: Cell<u32>,
    /// Logical width, logical height, scale.
    size: Cell<(u32, u32, f32)>,
    /// The window in device pixels.
    pixels: Cell<(u32, u32)>,
    /// The part of the window not covered by the system's bars.
    content: Cell<Option<ARect>>,
    /// The system bars and the cutout (top, right, bottom, left) and the
    /// keyboard's height, in pixels, from the Java side; they win over
    /// `content`.
    insets: Cell<Option<[i32; 5]>>,
    /// The part the keyboard covers, in logical pixels.
    keyboard: Cell<Option<[f32; 4]>>,
    safe_area: Cell<[f32; 4]>,
    redraw: Cell<bool>,
    clock: Cell<DisplayClock>,
    /// A choreographer callback is posted.
    posted: Cell<bool>,
    ime_allowed: Cell<bool>,
    /// The focused field's hints (`set_text_input`).
    hints: RefCell<crate::TextInputHints>,
    /// The fields Android's autofill knows (`set_autofill`).
    autofill: RefCell<crate::autofill::Sync>,
    /// The system's bars are hidden (immersive mode, `set_fullscreen`).
    fullscreen: Cell<bool>,
    /// The frame being presented is the one `on_redraw_needed` waits for.
    redraw_frame: Cell<bool>,
    /// The buffer size set for CPU frames.
    cpu_geometry: Cell<(u32, u32)>,
    shared: Rc<Shared>,
}

impl WindowState {
    /// Reads the window's size; a change (or `always`) is a `Resized`.
    fn refresh_size(&self, always: bool) {
        let native = self.native.get();
        if native == 0 {
            return;
        }
        let scale = self.shared.scale.get();
        // The size of the window: the surface's (from surfaceChanged), else
        // the activity's view (the content rect, from (0, 0)).
        // `ANativeWindow_getWidth` gives the size of the buffers instead,
        // and while a Vulkan swapchain is connected those keep the old size
        // after a turn of the device: the system then stretches the old
        // frame. It is the size only before the first of the others.
        let (pw, ph) = match (self.shared.surface_size.get(), self.content.get()) {
            // the surface's size from surfaceChanged: on time for the
            // redraw after a turn (the content rect comes later)
            (Some(size), _) => size,
            (None, Some(r)) if r.right > 0 && r.bottom > 0 => (r.right as u32, r.bottom as u32),
            // SAFETY: the live window (acquired).
            _ => unsafe { (ANativeWindow_getWidth(native as *mut ANativeWindow).max(1) as u32, ANativeWindow_getHeight(native as *mut ANativeWindow).max(1) as u32) },
        };
        let size = (((pw as f32 / scale).round() as u32).max(1), ((ph as f32 / scale).round() as u32).max(1), scale);
        let keyboard = self.insets.get().filter(|i| i[4] > 0).map(|i| {
            let h = i[4] as f32 / scale;
            [0.0, ph as f32 / scale - h, pw as f32 / scale, h]
        });
        let keyboard_changed = keyboard != self.keyboard.replace(keyboard);
        let safe = match (self.insets.get(), self.content.get()) {
            (Some(i), _) => [i[0] as f32 / scale, i[1] as f32 / scale, i[2] as f32 / scale, i[3] as f32 / scale],
            (None, Some(r)) if r.right > r.left && r.bottom > r.top => {
                [r.top as f32 / scale, (pw as i32 - r.right).max(0) as f32 / scale, (ph as i32 - r.bottom).max(0) as f32 / scale, r.left as f32 / scale]
            }
            _ => [0.0; 4],
        };
        // (every value is stored: no `||` that stops early)
        let size_changed = size != self.size.replace(size);
        let pixels_changed = (pw, ph) != self.pixels.replace((pw, ph));
        let safe_changed = safe != self.safe_area.replace(safe);
        let changed = keyboard_changed || size_changed || pixels_changed || safe_changed;
        if changed || always {
            trace!("android: window {}x{} px, {}x{} at scale {scale}, safe area {safe:?}", pw, ph, size.0, size.1);
            let mut events = self.shared.events.borrow_mut();
            events.retain(|e| !matches!(e, Event::Resized { window, .. } if *window == self.id));
            events.push(Event::Resized { window: self.id, width: size.0, height: size.1, scale });
            drop(events);
            let mut clock = self.clock.get();
            clock.reset();
            self.clock.set(clock);
            self.redraw.set(true);
        }
    }

    /// A frame went to the display: the clock learns of it, the next
    /// display frame is asked for.
    fn frame_done(self: &Rc<Self>, at: Instant) {
        let mut clock = self.clock.get();
        clock.presented(at);
        self.clock.set(clock);
        self.post_frame();
    }

    /// Asks the choreographer for the next display frame (once).
    fn post_frame(self: &Rc<Self>) {
        if self.posted.replace(true) {
            return;
        }
        unsafe extern "C" fn frame(_nanos: i64, data: *mut c_void) {
            let id = WindowId(data as usize as u64);
            let Some(sh) = shared() else { return };
            let Some(w) = sh.windows.borrow().iter().find(|w| w.id == id).cloned() else { return };
            w.posted.set(false);
            let now = Instant::now();
            let mut clock = w.clock.get();
            let frame = clock.display_frame(now);
            let holds = clock.holds(now);
            w.clock.set(clock);
            if let Some(time) = frame {
                sh.events.borrow_mut().retain(|e| !matches!(e, Event::Frame { window, .. } if *window == id));
                sh.push(Event::Frame { window: id, time });
                w.post_frame();
            } else if holds || clock.is_requested() {
                w.post_frame();
            }
        }
        // SAFETY: the app thread has a looper, so it has a choreographer.
        unsafe {
            let choreographer = AChoreographer_getInstance();
            if choreographer.is_null() {
                self.posted.set(false);
                return;
            }
            AChoreographer_postFrameCallback64(choreographer, frame, self.id.0 as usize as *mut c_void);
        }
    }
}

pub struct AndroidBackend {
    shared: Rc<Shared>,
}

impl AndroidBackend {
    pub fn connect() -> Result<Self, Error> {
        if let Some(shared) = shared() {
            return Ok(AndroidBackend { shared });
        }
        if activity().activity == 0 {
            return Err(Error("Android: no native activity: build and start the app with scripts/build_android.sh".into()));
        }
        // SAFETY: this thread gets a looper of its own; it is kept (acquired).
        let looper = unsafe {
            let l = ALooper_prepare(ALOOPER_ALLOW_NON_CALLBACKS);
            ALooper_acquire(l);
            l
        };
        let shared = Rc::new(Shared {
            looper,
            wake: Arc::new(Wake { looper: looper as usize, woken: AtomicBool::new(false) }),
            events: RefCell::default(),
            windows: RefCell::default(),
            queue: Cell::new(0),
            window: Cell::new(0),
            serial: Cell::new(0),
            content: Cell::new(None),
            surface_size: Cell::new(None),
            redraw_wait: Cell::new(false),
            redraw_since: Cell::new(None),
            scale: Cell::new(1.0),
            appearance: Cell::new(Appearance { pointer: PointerDevices::from_devices(false, true), ..Appearance::default() }),
            started: Cell::new(false),
            frozen: Cell::new(false),
            touches: RefCell::default(),
            mods: Cell::default(),
            insets: Cell::new(None),
            keyboard_slide: Cell::new(0.25),
            sensor: motion::Sensor::new(),
        });
        SHARED.with(|s| *s.borrow_mut() = Some(shared.clone()));
        activity().looper = looper as usize;
        shared.read_configuration();
        // what happened before (the window and the queue may be there)
        shared.take_notes();
        Ok(AndroidBackend { shared })
    }

    /// Runs the looper once: at most `ms` milliseconds (-1: until woken).
    fn poll(&self, ms: c_int) {
        let (mut fd, mut events, mut data) = (0, 0, std::ptr::null_mut());
        // SAFETY: our thread's looper.
        unsafe { ALooper_pollOnce(ms, &mut fd, &mut events, &mut data) };
    }

    fn collect_redraws(&self, now: Instant) -> Option<Duration> {
        let mut next: Option<Duration> = None;
        for w in self.shared.windows.borrow().iter() {
            if w.native.get() == 0 || !self.shared.started.get() {
                continue;
            }
            let mut clock = w.clock.get();
            if let Some(time) = clock.poll(now) {
                self.shared.push(Event::Frame { window: w.id, time });
            }
            w.clock.set(clock);
            if let Some(wait) = clock.deadline().map(|d| d.saturating_duration_since(now)) {
                next = Some(next.map_or(wait, |n| n.min(wait)));
            }
            if w.redraw.replace(false) {
                self.shared.push(Event::RedrawRequested { window: w.id });
            }
        }
        next
    }
}

impl BackendImpl for AndroidBackend {
    fn kind(&self) -> Backend {
        Backend::Android
    }

    fn create_window(&mut self, id: WindowId, desc: &WindowDesc) -> Result<Box<dyn WindowImpl>, Error> {
        if desc.popup.is_some() {
            return Err(Error("the Android backend has no popup windows".into()));
        }
        if !self.shared.windows.borrow().is_empty() {
            return Err(Error("the Android backend has one window: the activity's".into()));
        }
        // the activity's window comes a moment after the start: wait for it
        // (a renderer needs it right away)
        let until = Instant::now() + Duration::from_secs(10);
        while self.shared.window.get() == 0 && Instant::now() < until {
            self.shared.take_notes();
            if self.shared.window.get() == 0 {
                self.poll(50);
            }
        }
        if self.shared.window.get() == 0 {
            return Err(Error("Android: the activity has no window".into()));
        }
        let st = Rc::new(WindowState {
            id,
            native: Cell::new(self.shared.window.get()),
            serial: Cell::new(self.shared.serial.get()),
            size: Cell::new((0, 0, 0.0)),
            pixels: Cell::new((0, 0)),
            content: Cell::new(self.shared.content.get()),
            insets: Cell::new(self.shared.insets.get()),
            keyboard: Cell::new(None),
            safe_area: Cell::new([0.0; 4]),
            redraw: Cell::new(true),
            clock: Cell::new(DisplayClock::new(DEFAULT_FRAME_INTERVAL, FrameSource::Display)),
            posted: Cell::new(false),
            ime_allowed: Cell::new(false),
            hints: RefCell::default(),
            autofill: RefCell::default(),
            fullscreen: Cell::new(false),
            redraw_frame: Cell::new(false),
            cpu_geometry: Cell::new((0, 0)),
            shared: self.shared.clone(),
        });
        self.shared.windows.borrow_mut().push(st.clone());
        self.shared.started.set(true);
        st.refresh_size(true);
        Ok(Box::new(AndroidWindow { st }))
    }

    fn wait_events(&mut self, timeout: Option<Duration>) -> Vec<Event> {
        let deadline = timeout.map(|t| Instant::now() + t);
        loop {
            self.shared.take_notes();
            self.shared.read_input();
            // a new tilt ends the wait (the app reads it with `device_tilt`)
            let tilted = self.shared.sensor.read();
            let now = Instant::now();
            let next = self.collect_redraws(now);
            let woken = self.shared.wake.woken.swap(false, Ordering::SeqCst);
            if woken || tilted || !self.shared.events.borrow().is_empty() || deadline.is_some_and(|d| d <= now) {
                break;
            }
            let until = [deadline, next.map(|d| now + d)].into_iter().flatten().min();
            let ms = until.map_or(-1, |t| t.saturating_duration_since(now).as_millis().min(i32::MAX as u128) as c_int);
            self.poll(ms);
        }
        std::mem::take(&mut *self.shared.events.borrow_mut())
    }

    fn inject(&mut self, event: Event) {
        self.shared.push(event);
        self.shared.wake.wake();
    }

    fn waker(&self) -> Arc<dyn WakeImpl> {
        self.shared.wake.clone()
    }

    fn appearance(&self) -> Appearance {
        self.shared.appearance.get()
    }

    /// The game rotation vector sensor (motion.rs).
    fn set_device_tilt(&mut self, on: bool) -> bool {
        self.shared.sensor.set(self.shared.looper, on)
    }

    fn device_tilt(&self) -> Option<[f32; 2]> {
        self.shared.sensor.tilt()
    }

    fn device_tilt_running(&self) -> bool {
        self.shared.sensor.running()
    }

    /// `View.performHapticFeedback` (RenderfiActivity.haptic).
    fn haptic(&self, haptic: crate::Haptic) -> bool {
        self.haptic_after(haptic, Duration::ZERO).unwrap_or(false)
    }

    fn has_haptics(&self) -> bool {
        true
    }

    /// RenderfiActivity.haptic with a delay: a `Handler` of the Java UI
    /// thread plays it (that thread does not draw: about 1 ms exact).
    fn haptic_after(&self, haptic: crate::Haptic, delay: Duration) -> Option<bool> {
        use crate::Haptic as H;
        let kind = match haptic {
            H::Selection => 0,
            H::Light => 1,
            H::Medium => 2,
            H::Heavy => 3,
            H::Soft => 4,
            H::Rigid => 5,
            H::Success => 6,
            H::Warning => 7,
            H::Error => 8,
        };
        // to the nearest millisecond: the Handler counts in milliseconds
        let ms = ((delay.as_micros() + 500) / 1000).min(i64::MAX as u128) as i64;
        let args = [rf_jni::Value::Int(kind), rf_jni::Value::Long(ms)];
        Some(rf_jni::call("haptic", "(IJ)Z", rf_jni::Ret::Bool, &args, |_, v| matches!(v, rf_jni::Value::Bool(true))).unwrap_or(false))
    }
}

struct AndroidWindow {
    st: Rc<WindowState>,
}

impl WindowImpl for AndroidWindow {
    fn id(&self) -> WindowId {
        self.st.id
    }

    fn size(&self) -> (u32, u32, f32) {
        self.st.size.get()
    }

    /// Android counts in device pixels: the exact size.
    fn physical_size(&self) -> (u32, u32) {
        self.st.pixels.get()
    }

    fn safe_area(&self) -> [f32; 4] {
        self.st.safe_area.get()
    }

    fn keyboard_rect(&self) -> Option<[f32; 4]> {
        self.st.keyboard.get()
    }

    fn keyboard_slide(&self) -> (f32, [f32; 4]) {
        (self.st.shared.keyboard_slide.get(), crate::KEYBOARD_CURVE_ANDROID)
    }

    fn set_title(&mut self, _title: &str) {}

    fn is_maximized(&self) -> bool {
        true
    }

    fn is_visible(&self) -> bool {
        self.st.native.get() != 0 && self.st.shared.started.get()
    }

    /// The window can draw while Android lends it a surface.
    fn ready(&self) -> bool {
        self.is_visible()
    }

    fn set_cursor(&mut self, _cursor: CursorIcon) {}

    fn set_pointer_lock(&mut self, _lock: bool) -> bool {
        false
    }

    fn pointer_locked(&self) -> bool {
        false
    }

    fn request_redraw(&mut self) {
        self.st.redraw.set(true);
        self.st.shared.wake.wake();
    }

    fn request_frame(&mut self) -> Option<FrameTime> {
        let mut clock = self.st.clock.get();
        let time = clock.request(Instant::now());
        self.st.clock.set(clock);
        if time.is_none() {
            self.st.post_frame();
        }
        time
    }

    fn will_present(&mut self, _width: u32, _height: u32) {
        // the frame that comes now is the one a redraw waits for
        if self.st.shared.redraw_wait.get() {
            self.st.redraw_frame.set(true);
        }
        self.st.frame_done(Instant::now());
    }

    /// After the GPU presented (`Window::frame_presented`): a wait of
    /// `on_redraw_needed` ends with this frame.
    fn presented(&mut self, at: Instant) {
        self.st.frame_done(at);
        if self.st.redraw_frame.replace(false) && self.st.shared.redraw_wait.replace(false) {
            hand_back();
            if let Some(since) = self.st.shared.redraw_since.take() {
                trace!("android: the redraw Android waits for took {:.1} ms", since.elapsed().as_secs_f64() * 1000.0);
            }
        }
    }

    fn frame_interval(&self) -> Duration {
        self.st.clock.get().interval()
    }

    /// CPU frames: into the window's buffer (`ANativeWindow_lock`), red and
    /// blue swapped (the buffer is R, G, B, X bytes).
    fn present(&mut self, pixels: &[u32], width: u32, height: u32, stride: u32) -> Result<(), Error> {
        let native = self.st.native.get() as *mut ANativeWindow;
        if native.is_null() {
            return Ok(());
        }
        // SAFETY: the live window (acquired); the buffer is written inside
        // its bounds and posted.
        unsafe {
            if self.st.cpu_geometry.replace((width, height)) != (width, height) {
                ANativeWindow_setBuffersGeometry(native, width as i32, height as i32, WINDOW_FORMAT_RGBX_8888);
            }
            let mut buf: ANativeWindow_Buffer = std::mem::zeroed();
            if ANativeWindow_lock(native, &mut buf, std::ptr::null_mut()) != 0 {
                return Err(Error("ANativeWindow_lock failed".into()));
            }
            let rows = height.min(buf.height.max(0) as u32) as usize;
            let cols = width.min(buf.width.max(0) as u32) as usize;
            let dst = buf.bits as *mut u32;
            for y in 0..rows {
                let src = &pixels[y * stride as usize..][..cols];
                let out = std::slice::from_raw_parts_mut(dst.add(y * buf.stride as usize), cols);
                for (o, &p) in out.iter_mut().zip(src) {
                    // 0xAARRGGBB to the bytes R, G, B, X
                    *o = 0xFF00_0000 | (p & 0xFF00) | ((p >> 16) & 0xFF) | ((p & 0xFF) << 16);
                }
            }
            ANativeWindow_unlockAndPost(native);
        }
        self.presented(Instant::now());
        Ok(())
    }

    fn raw_handle(&self) -> RawHandle {
        RawHandle::AndroidNdk { a_native_window: self.st.native.get() as *mut c_void, serial: self.st.serial.get() }
    }

    /// The system's clipboard: text, and HTML with it.
    fn set_selection(&mut self, selection: Selection, data: MimeData) {
        if selection != Selection::Clipboard {
            return;
        }
        let text = data.items.iter().find(|d| crate::same_mime(&d.mime, crate::mime::TEXT)).and_then(|d| d.text()).map(|t| t.to_string());
        let html = data.items.iter().find(|d| crate::same_mime(&d.mime, crate::mime::HTML)).and_then(|d| d.text()).map(|t| t.to_string());
        let Some(text) = text.or_else(|| html.clone()) else { return };
        let r = rf_jni::call_built(
            "setClipboard",
            "(Ljava/lang/String;Ljava/lang/String;)V",
            rf_jni::Ret::Void,
            |env| vec![rf_jni::Value::Object(env.string(&text)), rf_jni::Value::Object(html.as_deref().map_or(std::ptr::null_mut(), |h| env.string(h)))],
            |_, _| (),
        );
        if let Err(e) = r {
            trace!("android: clipboard: {e}");
        }
    }

    /// The clipboard's text (other formats are not read yet).
    fn request_selection(&mut self, selection: Selection, want: Want) {
        let text = (selection == Selection::Clipboard)
            .then(|| rf_jni::call("clipboardText", "()Ljava/lang/String;", rf_jni::Ret::Object, &[], |env, v| match v {
                // SAFETY: the method returns a String or null.
                rf_jni::Value::Object(s) => (!s.is_null()).then(|| unsafe { env.text(s) }),
                _ => None,
            }))
            .and_then(Result::ok)
            .flatten();
        let offers: Vec<String> = text.iter().map(|_| crate::mime::TEXT.to_string()).collect();
        let e = match (super::clipboard::pick(&offers, |o| o.as_str(), &want), text) {
            (Some(pick), Some(text)) => Answer::for_pick(self.st.id, selection, &want, &pick).event(Some(text.into_bytes())),
            _ => Answer::for_want(self.st.id, selection, &want).event(None),
        };
        self.st.shared.push(e);
    }

    fn accept_drop(&mut self, _mime: Option<&str>, _action: DragAction) {}

    fn start_drag(&mut self, _data: MimeData, _actions: &[DragAction], _icon: Option<&DragIcon>) {
        self.st.shared.push(Event::DragEnded { window: self.st.id, action: None });
    }

    /// The keyboard on the screen shows while a field takes text (not for
    /// `inputmode="none"`).
    fn set_ime_allowed(&mut self, allowed: bool) {
        if self.st.ime_allowed.replace(allowed) == allowed {
            return;
        }
        let show = allowed && self.st.hints.borrow().keyboard != crate::Keyboard::None;
        if let Err(e) = rf_jni::call_void("showKeyboard", "(Z)V", &[rf_jni::Value::Bool(show)]) {
            trace!("android: keyboard: {e}");
        }
    }

    /// The keyboard starts again (`InputMethodManager.restartInput`): it
    /// forgets the composing text that the app kept already.
    fn reset_ime(&mut self) {
        if let Err(e) = rf_jni::call_void("resetInput", "()V", &[]) {
            trace!("android: reset the keyboard: {e}");
        }
    }

    fn takes_autofill(&self) -> bool {
        true
    }

    /// The fields with an autofill hint become the virtual children of
    /// the activity's text view, and the `AutofillManager` hears which one
    /// has the focus, what their texts are, and when the form is over
    /// (`crate::autofill::android_calls`; `RenderfiActivity.setAutofillFields`
    /// and `autofillNote`). What the service fills in comes back as
    /// `Note::Autofill`.
    fn set_autofill(&mut self, state: &rf_util::autofill::FormState) {
        use crate::autofill::AndroidCall;
        use rf_jni::Value::{Int, Object};
        let scale = self.st.size.get().2.max(0.01);
        let calls = {
            let mut sync = self.st.autofill.borrow_mut();
            let ops = sync.update(state, crate::autofill::android_usable);
            crate::autofill::android_calls(&ops, &sync, scale)
        };
        for call in calls {
            let note = |what: i32, id: i32, text: &str, rect: [i32; 4]| {
                rf_jni::call_built(
                    "autofillNote",
                    "(IILjava/lang/String;IIII)V",
                    rf_jni::Ret::Void,
                    |env| vec![Int(what), Int(id), Object(env.string(text)), Int(rect[0]), Int(rect[1]), Int(rect[2]), Int(rect[3])],
                    |_, _| (),
                )
            };
            // (the numbers RenderfiActivity.autofillNote reads)
            let r = match &call {
                AndroidCall::Commit => note(0, 0, "", [0; 4]),
                AndroidCall::Cancel => note(1, 0, "", [0; 4]),
                AndroidCall::Value { id, text } => note(2, *id, text, [0; 4]),
                AndroidCall::Exited { id } => note(3, *id, "", [0; 4]),
                AndroidCall::Entered { id, rect } => note(4, *id, "", *rect),
                AndroidCall::Structure(fields) => {
                    // seven numbers per field: the id, the box, the keyboard, the flags
                    let numbers: Vec<i32> = fields
                        .iter()
                        .flat_map(|f| [f.id, f.rect[0], f.rect[1], f.rect[2], f.rect[3], f.keyboard, f.secure as i32 | (f.multiline as i32) << 1 | (f.focused as i32) << 2 | (f.readonly as i32) << 3])
                        .collect();
                    let hints: Vec<&str> = fields.iter().map(|f| f.hint).collect();
                    let texts: Vec<&str> = fields.iter().map(|f| f.text.as_str()).collect();
                    rf_jni::call_built(
                        "setAutofillFields",
                        "([I[Ljava/lang/String;[Ljava/lang/String;)V",
                        rf_jni::Ret::Void,
                        // (no array: Java keeps the fields it has)
                        |env| vec![Object(env.int_array(&numbers).unwrap_or(std::ptr::null_mut())), Object(env.strings(&hints)), Object(env.strings(&texts))],
                        |_, _| (),
                    )
                }
            };
            if let Err(e) = r {
                trace!("android: autofill: {e}");
            }
        }
    }

    /// The field's hints, for the keyboard's next start.
    fn set_text_input(&mut self, hints: &crate::TextInputHints) {
        use crate::{Capitalize, EnterKey};
        *self.st.hints.borrow_mut() = hints.clone();
        // the numbers RenderfiActivity.setHints reads
        let keyboard = crate::autofill::android_keyboard(hints.keyboard);
        let enter = match hints.enter {
            EnterKey::Default => 0,
            EnterKey::Enter => 1,
            EnterKey::Done => 2,
            EnterKey::Go => 3,
            EnterKey::Next => 4,
            EnterKey::Previous => 5,
            EnterKey::Search => 6,
            EnterKey::Send => 7,
        };
        let capitalize = match hints.capitalize {
            Capitalize::None => 0,
            Capitalize::Sentences => 1,
            Capitalize::Words => 2,
            Capitalize::Characters => 3,
        };
        trace!("android: keyboard {keyboard}, enter key {enter}, capitals {capitalize}, autocorrect {}", hints.autocorrect);
        use rf_jni::Value::{Bool, Int};
        // (autofill has its own call: `set_autofill`)
        let r = rf_jni::call_void("setHints", "(IIIZZZ)V", &[Int(keyboard), Int(enter), Int(capitalize), Bool(hints.autocorrect), Bool(hints.secure), Bool(hints.multiline)]);
        if let Err(e) = r {
            trace!("android: keyboard hints: {e}");
        }
    }

    fn set_ime_cursor_area(&mut self, _x: f32, _y: f32, _width: f32, _height: f32) {}

    /// Immersive mode: the status bar and the navigation bar hide, a swipe
    /// from the edge shows them for a moment. The activity keeps the mode
    /// when the app comes back. The new insets (only the camera cutout is
    /// left) come as a `Resized`.
    fn set_fullscreen(&mut self, fullscreen: bool) {
        if self.st.fullscreen.replace(fullscreen) == fullscreen {
            return;
        }
        if let Err(e) = rf_jni::call_void("setImmersive", "(Z)V", &[rf_jni::Value::Bool(fullscreen)]) {
            trace!("android: immersive mode: {e}");
        }
    }

    fn is_fullscreen(&self) -> bool {
        self.st.fullscreen.get()
    }
}

impl Drop for AndroidWindow {
    fn drop(&mut self) {
        let st = &self.st;
        st.shared.windows.borrow_mut().retain(|w| !Rc::ptr_eq(w, st));
    }
}
