//! The NDK names the Android backend uses: `libandroid` (the native
//! activity, the looper, input, windows, the configuration, the
//! choreographer, the sensors) and `liblog`. Written by hand from the NDK
//! headers; this file holds no logic. All of it is public, stable NDK API (API 29+).

#![allow(non_camel_case_types, non_snake_case, dead_code)]

use std::ffi::{c_char, c_int, c_void};

pub type ANativeWindow = c_void;
pub type AInputQueue = c_void;
pub type AInputEvent = c_void;
pub type ALooper = c_void;
pub type AConfiguration = c_void;
pub type AChoreographer = c_void;
pub type ASensorManager = c_void;
pub type ASensor = c_void;
pub type ASensorEventQueue = c_void;

/// `ASensorEvent` (android/sensor.h): 104 bytes; `data` holds the values.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ASensorEvent {
    pub version: i32,
    pub sensor: i32,
    pub kind: i32,
    pub reserved0: i32,
    pub timestamp: i64,
    pub data: [f32; 16],
    pub flags: u32,
    pub reserved1: [i32; 3],
}

pub type ActivityFn = Option<unsafe extern "C" fn(activity: *mut ANativeActivity)>;
pub type WindowFn = Option<unsafe extern "C" fn(activity: *mut ANativeActivity, window: *mut ANativeWindow)>;
pub type QueueFn = Option<unsafe extern "C" fn(activity: *mut ANativeActivity, queue: *mut AInputQueue)>;

/// `ANativeActivityCallbacks` (android/native_activity.h).
#[repr(C)]
pub struct ANativeActivityCallbacks {
    pub onStart: ActivityFn,
    pub onResume: ActivityFn,
    pub onSaveInstanceState: Option<unsafe extern "C" fn(activity: *mut ANativeActivity, out_size: *mut usize) -> *mut c_void>,
    pub onPause: ActivityFn,
    pub onStop: ActivityFn,
    pub onDestroy: ActivityFn,
    pub onWindowFocusChanged: Option<unsafe extern "C" fn(activity: *mut ANativeActivity, has_focus: c_int)>,
    pub onNativeWindowCreated: WindowFn,
    pub onNativeWindowResized: WindowFn,
    pub onNativeWindowRedrawNeeded: WindowFn,
    pub onNativeWindowDestroyed: WindowFn,
    pub onInputQueueCreated: QueueFn,
    pub onInputQueueDestroyed: QueueFn,
    pub onContentRectChanged: Option<unsafe extern "C" fn(activity: *mut ANativeActivity, rect: *const ARect)>,
    pub onConfigurationChanged: ActivityFn,
    pub onLowMemory: ActivityFn,
}

/// `ANativeActivity` (android/native_activity.h).
#[repr(C)]
pub struct ANativeActivity {
    pub callbacks: *mut ANativeActivityCallbacks,
    pub vm: *mut c_void,
    pub env: *mut c_void,
    pub clazz: *mut c_void,
    pub internalDataPath: *const c_char,
    pub externalDataPath: *const c_char,
    pub sdkVersion: i32,
    pub instance: *mut c_void,
    pub assetManager: *mut c_void,
    pub obbPath: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ARect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// `ANativeWindow_Buffer`.
#[repr(C)]
pub struct ANativeWindow_Buffer {
    pub width: i32,
    pub height: i32,
    pub stride: i32,
    pub format: i32,
    pub bits: *mut c_void,
    pub reserved: [u32; 6],
}

pub type LooperCallback = Option<unsafe extern "C" fn(fd: c_int, events: c_int, data: *mut c_void) -> c_int>;
pub type FrameCallback64 = unsafe extern "C" fn(frame_time_nanos: i64, data: *mut c_void);

#[link(name = "android")]
unsafe extern "C" {
    pub fn ANativeActivity_finish(activity: *mut ANativeActivity);

    pub fn ALooper_prepare(opts: c_int) -> *mut ALooper;
    pub fn ALooper_pollOnce(timeout_ms: c_int, out_fd: *mut c_int, out_events: *mut c_int, out_data: *mut *mut c_void) -> c_int;
    pub fn ALooper_wake(looper: *mut ALooper);
    pub fn ALooper_acquire(looper: *mut ALooper);

    pub fn AInputQueue_attachLooper(queue: *mut AInputQueue, looper: *mut ALooper, ident: c_int, callback: LooperCallback, data: *mut c_void);
    pub fn AInputQueue_detachLooper(queue: *mut AInputQueue);
    pub fn AInputQueue_getEvent(queue: *mut AInputQueue, out_event: *mut *mut AInputEvent) -> i32;
    pub fn AInputQueue_preDispatchEvent(queue: *mut AInputQueue, event: *mut AInputEvent) -> i32;
    pub fn AInputQueue_finishEvent(queue: *mut AInputQueue, event: *mut AInputEvent, handled: c_int);

    pub fn AInputEvent_getType(event: *const AInputEvent) -> i32;
    pub fn AInputEvent_getSource(event: *const AInputEvent) -> i32;
    pub fn AMotionEvent_getAction(event: *const AInputEvent) -> i32;
    pub fn AMotionEvent_getPointerCount(event: *const AInputEvent) -> usize;
    pub fn AMotionEvent_getPointerId(event: *const AInputEvent, index: usize) -> i32;
    pub fn AMotionEvent_getToolType(event: *const AInputEvent, index: usize) -> i32;
    pub fn AMotionEvent_getX(event: *const AInputEvent, index: usize) -> f32;
    pub fn AMotionEvent_getY(event: *const AInputEvent, index: usize) -> f32;
    pub fn AMotionEvent_getAxisValue(event: *const AInputEvent, axis: i32, index: usize) -> f32;
    pub fn AMotionEvent_getButtonState(event: *const AInputEvent) -> i32;
    pub fn AMotionEvent_getMetaState(event: *const AInputEvent) -> i32;
    pub fn AKeyEvent_getAction(event: *const AInputEvent) -> i32;
    pub fn AKeyEvent_getKeyCode(event: *const AInputEvent) -> i32;
    pub fn AKeyEvent_getMetaState(event: *const AInputEvent) -> i32;
    pub fn AKeyEvent_getRepeatCount(event: *const AInputEvent) -> i32;

    pub fn ANativeWindow_acquire(window: *mut ANativeWindow);
    pub fn ANativeWindow_release(window: *mut ANativeWindow);
    pub fn ANativeWindow_getWidth(window: *mut ANativeWindow) -> i32;
    pub fn ANativeWindow_getHeight(window: *mut ANativeWindow) -> i32;
    pub fn ANativeWindow_setBuffersGeometry(window: *mut ANativeWindow, width: i32, height: i32, format: i32) -> i32;
    pub fn ANativeWindow_lock(window: *mut ANativeWindow, out_buffer: *mut ANativeWindow_Buffer, dirty: *mut ARect) -> i32;
    pub fn ANativeWindow_unlockAndPost(window: *mut ANativeWindow) -> i32;

    pub fn AConfiguration_new() -> *mut AConfiguration;
    pub fn AConfiguration_delete(config: *mut AConfiguration);
    pub fn AConfiguration_fromAssetManager(config: *mut AConfiguration, assets: *mut c_void);
    pub fn AConfiguration_getDensity(config: *mut AConfiguration) -> i32;
    pub fn AConfiguration_getUiModeNight(config: *mut AConfiguration) -> i32;

    pub fn ASensorManager_getInstance() -> *mut ASensorManager;
    pub fn ASensorManager_getDefaultSensor(manager: *mut ASensorManager, kind: c_int) -> *const ASensor;
    pub fn ASensorManager_createEventQueue(manager: *mut ASensorManager, looper: *mut ALooper, ident: c_int, callback: LooperCallback, data: *mut c_void) -> *mut ASensorEventQueue;
    pub fn ASensorManager_destroyEventQueue(manager: *mut ASensorManager, queue: *mut ASensorEventQueue) -> c_int;
    pub fn ASensorEventQueue_enableSensor(queue: *mut ASensorEventQueue, sensor: *const ASensor) -> c_int;
    pub fn ASensorEventQueue_disableSensor(queue: *mut ASensorEventQueue, sensor: *const ASensor) -> c_int;
    pub fn ASensorEventQueue_setEventRate(queue: *mut ASensorEventQueue, sensor: *const ASensor, usec: i32) -> c_int;
    pub fn ASensorEventQueue_getEvents(queue: *mut ASensorEventQueue, events: *mut ASensorEvent, count: usize) -> isize;

    pub fn AChoreographer_getInstance() -> *mut AChoreographer;
    pub fn AChoreographer_postFrameCallback64(choreographer: *mut AChoreographer, callback: FrameCallback64, data: *mut c_void);
}

#[link(name = "log")]
unsafe extern "C" {
    pub fn __android_log_write(priority: c_int, tag: *const c_char, text: *const c_char) -> c_int;
}

pub const LOG_INFO: c_int = 4;

// ALooper_pollOnce results
pub const ALOOPER_POLL_WAKE: c_int = -1;
pub const ALOOPER_POLL_TIMEOUT: c_int = -3;
pub const ALOOPER_POLL_ERROR: c_int = -4;
/// `ALOOPER_PREPARE_ALLOW_NON_CALLBACKS`.
pub const ALOOPER_ALLOW_NON_CALLBACKS: c_int = 1;
/// The ident of the input queue in our looper.
pub const IDENT_INPUT: c_int = 1;

// AInputEvent types and motion actions
pub const INPUT_EVENT_TYPE_KEY: i32 = 1;
pub const INPUT_EVENT_TYPE_MOTION: i32 = 2;
pub const ACTION_MASK: i32 = 0xff;
pub const ACTION_POINTER_INDEX_SHIFT: i32 = 8;
pub const ACTION_DOWN: i32 = 0;
pub const ACTION_UP: i32 = 1;
pub const ACTION_MOVE: i32 = 2;
pub const ACTION_CANCEL: i32 = 3;
pub const ACTION_POINTER_DOWN: i32 = 5;
pub const ACTION_POINTER_UP: i32 = 6;
pub const ACTION_HOVER_MOVE: i32 = 7;
pub const ACTION_SCROLL: i32 = 8;
pub const AXIS_VSCROLL: i32 = 9;
pub const AXIS_HSCROLL: i32 = 10;
pub const TOOL_TYPE_STYLUS: i32 = 2;
pub const TOOL_TYPE_MOUSE: i32 = 3;
pub const TOOL_TYPE_ERASER: i32 = 4;
pub const BUTTON_SECONDARY: i32 = 2;
pub const BUTTON_TERTIARY: i32 = 4;

// AKeyEvent actions and meta states
pub const KEY_ACTION_DOWN: i32 = 0;
pub const KEY_ACTION_UP: i32 = 1;
pub const META_SHIFT_ON: i32 = 0x1;
pub const META_ALT_ON: i32 = 0x2;
pub const META_CTRL_ON: i32 = 0x1000;
pub const META_META_ON: i32 = 0x10000;

// window buffer format
pub const WINDOW_FORMAT_RGBX_8888: i32 = 2;

// AConfiguration
pub const UI_MODE_NIGHT_YES: i32 = 2;
pub const DENSITY_DEFAULT: i32 = 160;
